use anyhow::{Context, Result, bail};
use image::{ExtendedColorType, ImageEncoder};
use resvg::{tiny_skia, usvg};
use std::{
    fs::{self, OpenOptions},
    io::{self, BufRead, Read, Write},
    path::PathBuf,
    time::Duration,
};

mod atlas;

const MAX_INPUT: usize = 16 * 1024 * 1024;
const MAX_PIXELS: u64 = 16_777_216;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Format {
    Png,
    Jpg,
    Ico,
}

impl Format {
    fn parse(value: &str) -> Result<Self> {
        match value.to_lowercase().as_str() {
            "png" => Ok(Self::Png),
            "jpg" | "jpeg" => Ok(Self::Jpg),
            "ico" => Ok(Self::Ico),
            _ => bail!("Неизвестный формат {value:?}. Выберите png, jpg или ico"),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpg => "jpg",
            Self::Ico => "ico",
        }
    }
}

const HELP: &str = "svg-utils — SVG → PNG / JPG / ICO

Без аргументов: интерактивный режим.
С аргументами: svg-utils <SVG> [ОПЦИИ]
Атлас: svg-utils atlas ПАПКА --square -s 32 --lua -o icons.png
Подробнее: svg-utils atlas --help

SVG — путь к файлу, HTTP(S)-ссылка, SVG-код в кавычках или - для stdin.

  -i, --input <SVG>      Источник вместо позиционного аргумента
  -s, --size <WxH>       32 или 256x128 (по умолчанию 32x32)
  -f, --format <FORMAT>  png, jpg, jpeg или ico
  -o, --output <PATH>    Выходной файл (по умолчанию output.<формат>)
  -h, --help             Справка
  -V, --version          Версия

Формат берётся из --format, иначе из расширения --output, иначе PNG.
Существующие файлы не перезаписываются. ICO: максимум 256x256.

Примеры:
  svg-utils icon.svg -s 256x128 -o icon.png
  svg-utils https://example.com/icon.svg -s 32x32 -f ico -o icon.ico
  svg-utils --input '<svg xmlns=\"http://www.w3.org/2000/svg\"/>' -f png
  cat icon.svg | svg-utils - -s 16x16 -o icon.png";

#[derive(Debug)]
struct Cli {
    source: String,
    size: (u32, u32),
    format: Format,
    output: PathBuf,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Cli> {
    let mut args = args.into_iter();
    let (mut source, mut size, mut format, mut output) = (None, None, None, None);
    let mut positional_only = false;
    while let Some(arg) = args.next() {
        if !positional_only && arg == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && arg.starts_with('-') && arg != "-" {
            let (flag, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            let slot = match flag {
                "-i" | "--input" => &mut source,
                "-s" | "--size" => &mut size,
                "-f" | "--format" => &mut format,
                "-o" | "--output" => &mut output,
                _ => bail!("Неизвестный аргумент {flag}. Справка: --help"),
            };
            if slot.is_some() {
                bail!("Аргумент {flag} указан повторно");
            }
            let value = inline
                .map(str::to_owned)
                .or_else(|| args.next())
                .with_context(|| format!("Для {flag} требуется значение"))?;
            if value.is_empty() {
                bail!("Для {flag} требуется непустое значение");
            }
            *slot = Some(value);
        } else if source.replace(arg).is_some() {
            bail!("Укажите только один источник SVG");
        }
    }
    let source = source.context("Укажите источник SVG. Справка: --help")?;
    let format = if let Some(value) = format {
        Format::parse(&value)?
    } else if let Some(ext) = output
        .as_ref()
        .and_then(|p| std::path::Path::new(p).extension())
    {
        Format::parse(ext.to_str().context("Некорректное расширение файла")?)?
    } else {
        Format::Png
    };
    let size = parse_size(size.as_deref().unwrap_or("32x32"))?;
    if format == Format::Ico && (size.0 > 256 || size.1 > 256) {
        bail!("ICO поддерживает максимум 256x256");
    }
    let output = output.unwrap_or_else(|| format!("output.{}", format.extension()));
    let output = output_path(&output, format)?;
    Ok(Cli {
        source,
        size,
        format,
        output,
    })
}

fn load_source(source: &str) -> Result<Vec<u8>> {
    let source = source.trim().trim_start_matches('\u{feff}');
    if source.starts_with('<') {
        if source.len() > MAX_INPUT {
            bail!("Файл превышает 16 МиБ.");
        }
        Ok(source.as_bytes().to_vec())
    } else if source.starts_with("https://") || source.starts_with("http://") {
        download(source)
    } else {
        read_limited(
            fs::File::open(source).with_context(|| format!("Не удалось открыть {source}"))?,
        )
    }
}

fn prompt(input: &mut impl BufRead, message: &str) -> Result<String> {
    print!("{message}");
    io::stdout().flush()?;
    let mut line = String::new();
    if input.take((MAX_INPUT + 1) as u64).read_line(&mut line)? == 0 {
        bail!("Ввод завершён. Конвертация отменена.");
    }
    if line.len() > MAX_INPUT {
        bail!("Ввод превышает 16 МиБ.");
    }
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn read_limited(reader: impl Read) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    reader.take((MAX_INPUT + 1) as u64).read_to_end(&mut data)?;
    if data.len() > MAX_INPUT {
        bail!("Файл превышает 16 МиБ.");
    }
    Ok(data)
}

fn read_source(input: &mut impl BufRead) -> Result<Vec<u8>> {
    println!("Введите HTTP(S)-ссылку, путь к .svg или сам SVG-код.");
    println!(
        "Многострочный SVG завершится автоматически; при необходимости введите END отдельной строкой."
    );
    loop {
        let first = prompt(input, "SVG > ")?;
        let source = first.trim().trim_start_matches('\u{feff}');
        if source.is_empty() {
            continue;
        }
        let result = if source.starts_with('<') {
            let mut svg = source.to_string();
            while roxmltree::Document::parse(&svg).is_err() && !svg.contains("</svg>") {
                let next = prompt(input, "... > ")?;
                if next.trim() == "END" {
                    break;
                }
                if svg.len() + next.len() + 1 > MAX_INPUT {
                    bail!("Файл превышает 16 МиБ.");
                }
                svg.push('\n');
                svg.push_str(&next);
            }
            Ok(svg.into_bytes())
        } else {
            load_source(source.trim_matches('"'))
        };
        match result {
            Ok(data) => return Ok(data),
            Err(error) => eprintln!("Ошибка: {error:#}. Попробуйте ещё раз."),
        }
    }
}

fn download(url: &str) -> Result<Vec<u8>> {
    let response = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent(concat!("svg-utils/", env!("CARGO_PKG_VERSION")))
        .build()?
        .get(url)
        .send()
        .context("Не удалось загрузить файл")?
        .error_for_status()
        .context("Сервер вернул ошибку")?;
    read_limited(response)
}

fn parse_size(value: &str) -> Result<(u32, u32)> {
    let normalized = value.trim().to_lowercase().replace('×', "x");
    let (width, height) = normalized
        .split_once('x')
        .unwrap_or((&normalized, &normalized));
    let width: u32 = width.trim().parse().context("Некорректная ширина")?;
    let height: u32 = height.trim().parse().context("Некорректная высота")?;
    if width == 0 || height == 0 {
        bail!("Ширина и высота должны быть больше нуля");
    }
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        bail!("Размер слишком большой: максимум {MAX_PIXELS} пикселей");
    }
    Ok((width, height))
}

fn choose_size(input: &mut impl BufRead, format: Format) -> Result<(u32, u32)> {
    println!("Размер: [1] 16x16  [2] 32x32  [3] 32x16  [4] свой размер");
    if format == Format::Ico {
        println!("ICO: ширина и высота от 1 до 256.");
    }
    loop {
        let choice = prompt(
            input,
            "Выберите пресет или введите размер (например: 256x128) [2]: ",
        )?;
        let value = match choice.trim() {
            "1" => "16x16".to_string(),
            "" | "2" => "32x32".to_string(),
            "3" => "32x16".to_string(),
            "4" | "x" => prompt(input, "Введите размер (например: 256x128): ")?,
            value => value.to_string(),
        };
        match parse_size(&value) {
            Ok((w, h)) if format == Format::Ico && (w > 256 || h > 256) => {
                eprintln!("ICO поддерживает максимум 256x256. Выберите другой размер.")
            }
            Ok(size) => return Ok(size),
            Err(error) => eprintln!("Ошибка: {error}. Попробуйте ещё раз."),
        }
    }
}

fn choose_format(input: &mut impl BufRead) -> Result<Format> {
    loop {
        match prompt(input, "Формат: [1] PNG  [2] JPG  [3] ICO [1]: ")?
            .trim()
            .to_lowercase()
            .as_str()
        {
            "" | "1" | "png" => return Ok(Format::Png),
            "2" | "jpg" | "jpeg" => return Ok(Format::Jpg),
            "3" | "ico" => return Ok(Format::Ico),
            _ => eprintln!("Выберите PNG, JPG или ICO."),
        }
    }
}

fn parse_svg(data: &[u8]) -> Result<usvg::Tree> {
    let mut options = usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    // Only embedded images are resolved, never external file references.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    usvg::Tree::from_data(data, &options).context("Некорректный или неподдерживаемый SVG")
}

fn render(tree: &usvg::Tree, width: u32, height: u32, format: Format) -> Result<Vec<u8>> {
    encode_pixmap(&rasterize(tree, width, height)?, format)
}

fn rasterize(tree: &usvg::Tree, width: u32, height: u32) -> Result<tiny_skia::Pixmap> {
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .context("Не удалось выделить память для изображения")?;
    let size = tree.size();
    let scale = (width as f32 / size.width()).min(height as f32 / size.height());
    let transform = tiny_skia::Transform::from_row(
        scale,
        0.0,
        0.0,
        scale,
        (width as f32 - size.width() * scale) / 2.0,
        (height as f32 - size.height() * scale) / 2.0,
    );
    resvg::render(tree, transform, &mut pixmap.as_mut());
    Ok(pixmap)
}

fn encode_pixmap(pixmap: &tiny_skia::Pixmap, format: Format) -> Result<Vec<u8>> {
    let (width, height) = (pixmap.width(), pixmap.height());
    let mut encoded = Vec::new();
    if format == Format::Jpg {
        // Composite premultiplied RGBA onto white before JPEG encoding.
        let rgb: Vec<u8> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let white = 255 - p.alpha();
                [p.red() + white, p.green() + white, p.blue() + white]
            })
            .collect();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 95).write_image(
            &rgb,
            width,
            height,
            ExtendedColorType::Rgb8,
        )?;
    } else {
        let rgba: Vec<u8> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let p = p.demultiply();
                [p.red(), p.green(), p.blue(), p.alpha()]
            })
            .collect();
        match format {
            Format::Png => image::codecs::png::PngEncoder::new(&mut encoded).write_image(
                &rgba,
                width,
                height,
                ExtendedColorType::Rgba8,
            )?,
            Format::Ico => image::codecs::ico::IcoEncoder::new(&mut encoded).write_image(
                &rgba,
                width,
                height,
                ExtendedColorType::Rgba8,
            )?,
            Format::Jpg => unreachable!(),
        }
    }
    Ok(encoded)
}

fn output_path(value: &str, format: Format) -> Result<PathBuf> {
    let mut path = PathBuf::from(value);
    if path.extension().is_none() {
        path.set_extension(format.extension());
    }
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    if ext != format.extension() && !(format == Format::Jpg && ext == "jpeg") {
        bail!("Расширение файла должно быть .{}", format.extension());
    }
    Ok(path)
}

fn write_output(path: &std::path::Path, data: &[u8]) -> Result<()> {
    // create_new prevents accidental overwrites, including dangling symlinks.
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .with_context(|| format!("Не удалось создать {}", path.display()))?;
    if let Err(error) = file.write_all(data).and_then(|()| file.flush()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(error).context("Не удалось сохранить файл");
    }
    Ok(())
}

fn save(input: &mut impl BufRead, data: &[u8], format: Format) -> Result<PathBuf> {
    let default = format!("output.{}", format.extension());
    loop {
        let answer = prompt(input, &format!("Сохранить как [{default}]: "))?;
        let path = output_path(
            if answer.trim().is_empty() {
                &default
            } else {
                answer.trim().trim_matches('"')
            },
            format,
        );
        match path.and_then(|path| {
            write_output(&path, data)?;
            Ok(path)
        }) {
            Ok(path) => return Ok(path),
            Err(error) => eprintln!("Ошибка: {error:#}. Укажите другой путь."),
        }
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "atlas") {
        return atlas::run(args.into_iter().skip(1).collect());
    }
    if args.first().is_some_and(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--version" || a == "-V") {
        println!("svg-utils {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if !args.is_empty() {
        let cli = parse_args(args)?;
        let data = if cli.source == "-" {
            read_limited(io::stdin().lock())?
        } else {
            load_source(&cli.source)?
        };
        let tree = parse_svg(&data)?;
        let (width, height) = cli.size;
        let encoded = render(&tree, width, height, cli.format)?;
        write_output(&cli.output, &encoded)?;
        println!(
            "Готово: {} ({width}x{height}, {})",
            cli.output.display(),
            cli.format.extension().to_uppercase()
        );
        return Ok(());
    }
    println!("SVG → PNG / JPG / ICO\n");
    let stdin = io::stdin();
    let mut input = stdin.lock();
    let tree = loop {
        match parse_svg(&read_source(&mut input)?) {
            Ok(tree) => break tree,
            Err(error) => eprintln!("Ошибка: {error:#}. Введите SVG заново."),
        }
    };
    let format = choose_format(&mut input)?;
    let (width, height) = choose_size(&mut input, format)?;
    let data = render(&tree, width, height, format).context("Не удалось преобразовать SVG")?;
    let path = save(&mut input, &data, format)?;
    println!(
        "Готово: {} ({width}x{height}, {})",
        path.display(),
        format.extension().to_uppercase()
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Ошибка: {error:#}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SVG: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="red" fill-opacity="0.5"/></svg>"#;

    #[test]
    fn cli_defaults_and_format_inference() {
        let parse = |args: &[&str]| parse_args(args.iter().map(|s| s.to_string()));
        let cli = parse(&["icon.svg"]).unwrap();
        assert_eq!(cli.source, "icon.svg");
        assert_eq!(cli.size, (32, 32));
        assert_eq!(cli.format, Format::Png);
        assert_eq!(cli.output, PathBuf::from("output.png"));
        let cli = parse(&["--input=icon.svg", "--size=256x128", "-o", "icon.JPEG"]).unwrap();
        assert_eq!(cli.size, (256, 128));
        assert_eq!(cli.format, Format::Jpg);
        let cli = parse(&["--format", "ico", "-o", "icon", "--", "-input.svg"]).unwrap();
        assert_eq!(cli.source, "-input.svg");
        assert_eq!(cli.output, PathBuf::from("icon.ico"));
    }

    #[test]
    fn cli_rejects_invalid_or_ambiguous_arguments() {
        for args in [
            vec!["--size", "32x32"],
            vec!["icon.svg", "--size"],
            vec!["icon.svg", "--size=0x16"],
            vec!["icon.svg", "--format=gif"],
            vec!["icon.svg", "--format=ico", "--size=512x16"],
            vec!["icon.svg", "--format=jpg", "--output=icon.png"],
            vec!["icon.svg", "--output=icon.gif"],
            vec!["icon.svg", "--unknown"],
            vec!["icon.svg", "--input=other.svg"],
            vec!["icon.svg", "--size=16x16", "-s", "32x32"],
            vec!["--input="],
        ] {
            assert!(
                parse_args(args.iter().map(|s| s.to_string())).is_err(),
                "{args:?}"
            );
        }
    }

    #[test]
    fn sizes_and_invalid_input() {
        for text in ["256x128", " 256 X 128 ", "256×128"] {
            assert_eq!(parse_size(text).unwrap(), (256, 128));
        }
        for text in ["0x16", "16x0", "-1x16", "abc", "16x16x16", "999999x999999"] {
            assert!(parse_size(text).is_err(), "{text}");
        }
    }

    #[test]
    fn formats_dimensions_transparency_and_white_background() {
        let tree = parse_svg(SVG).unwrap();
        for (format, decoder) in [
            (Format::Png, image::ImageFormat::Png),
            (Format::Jpg, image::ImageFormat::Jpeg),
            (Format::Ico, image::ImageFormat::Ico),
        ] {
            let encoded = render(&tree, 32, 16, format).unwrap();
            let decoded = image::load_from_memory_with_format(&encoded, decoder)
                .unwrap()
                .to_rgba8();
            assert_eq!(decoded.dimensions(), (32, 16));
            let edge = decoded.get_pixel(0, 8).0;
            let center = decoded.get_pixel(16, 8).0;
            if format == Format::Jpg {
                assert!(edge[0] > 245 && edge[1] > 245 && edge[2] > 245);
                assert!(center[0] > 245 && (120..140).contains(&center[1]));
            } else {
                assert_eq!(edge[3], 0);
                assert_eq!(center[0], 255);
                assert!((127..=128).contains(&center[3]));
            }
        }
    }

    #[test]
    fn multiline_svg_does_not_consume_next_prompt() {
        let mut input = io::Cursor::new(b"<svg xmlns=\"http://www.w3.org/2000/svg\">\n<rect width=\"16\" height=\"16\"/>\n</svg>\npng\n");
        let data = read_source(&mut input).unwrap();
        assert!(parse_svg(&data).is_ok());
        assert_eq!(prompt(&mut input, "").unwrap(), "png");
    }

    #[test]
    fn eof_and_ico_size_retry() {
        assert!(prompt(&mut io::Cursor::new(b""), "").is_err());
        let mut input = io::Cursor::new(b"512x512\n4\n256x128\n");
        assert_eq!(choose_size(&mut input, Format::Ico).unwrap(), (256, 128));
    }
}
