//! PNG atlas mode. Each source occupies one fixed-size cell, in input order.
use super::*;
#[path = "catalog.rs"]
mod catalog;
use catalog::{expand, lua_table};

#[derive(Clone, Copy)]
enum Mode {
    Mixed,
    Svg,
    Png,
}

impl Mode {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "svg+png" => Ok(Self::Mixed),
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            _ => bail!("Режим: svg+png, svg или png"),
        }
    }
}

fn cell(
    data: &[u8],
    size: (u32, u32),
    mode: Mode,
    options: &usvg::Options,
) -> Result<tiny_skia::Pixmap> {
    let png = data.starts_with(b"\x89PNG\r\n\x1a\n");
    if matches!((mode, png), (Mode::Svg, true) | (Mode::Png, false)) {
        bail!("Тип изображения не соответствует выбранному --mode");
    }
    if !png {
        let tree = usvg::Tree::from_data(data, options)?;
        return rasterize(&tree, size.0, size.1);
    }
    let mut reader =
        image::ImageReader::with_format(io::Cursor::new(data), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_PIXELS * 8);
    reader.limits(limits);
    let decoded = reader.decode()?;
    if u64::from(decoded.width()) * u64::from(decoded.height()) > MAX_PIXELS {
        bail!("Входной PNG слишком большой: максимум {MAX_PIXELS} пикселей");
    }
    // Resize premultiplied pixels to avoid dark or colored fringes around transparency.
    let mut rgba = decoded.to_rgba8();
    for p in rgba.pixels_mut() {
        for c in 0..3 {
            p[c] = ((u16::from(p[c]) * u16::from(p[3]) + 127) / 255) as u8;
        }
    }
    let resized = image::DynamicImage::ImageRgba8(rgba)
        .resize(size.0, size.1, image::imageops::FilterType::Triangle)
        .to_rgba8();
    let mut result =
        tiny_skia::Pixmap::new(size.0, size.1).context("Не удалось выделить память для иконки")?;
    let x = (size.0 - resized.width()) / 2;
    let y = (size.1 - resized.height()) / 2;
    for (row, bytes) in resized
        .as_raw()
        .chunks_exact(resized.width() as usize * 4)
        .enumerate()
    {
        let start = ((y as usize + row) * size.0 as usize + x as usize) * 4;
        result.data_mut()[start..start + bytes.len()].copy_from_slice(bytes);
    }
    Ok(result)
}

fn number(value: &str, name: &str) -> Result<u32> {
    value
        .parse()
        .with_context(|| format!("{name}: требуется целое неотрицательное число"))
}

fn layout(count: usize, size: (u32, u32), lines: u32, gap: u32) -> Result<(u32, u32, u32)> {
    if count == 0 || lines == 0 {
        bail!("Нужна хотя бы одна иконка; lines должно быть больше нуля");
    }
    let count = u32::try_from(count).context("Слишком много иконок")?;
    if lines > count {
        bail!("lines не должно превышать число иконок ({count})");
    }
    let columns = count.div_ceil(lines);
    let width = u64::from(columns) * u64::from(size.0) + u64::from(columns - 1) * u64::from(gap);
    let height = u64::from(lines) * u64::from(size.1) + u64::from(lines - 1) * u64::from(gap);
    if width == 0
        || height == 0
        || width > MAX_PIXELS
        || height > MAX_PIXELS
        || width * height > MAX_PIXELS
    {
        bail!("Атлас слишком большой: максимум {MAX_PIXELS} пикселей");
    }
    Ok((width as u32, height as u32, columns))
}

fn build(
    sources: &[String],
    size: (u32, u32),
    lines: u32,
    gap: u32,
    square: bool,
    mode: Mode,
) -> Result<(Vec<u8>, u32, u32)> {
    let (count, lines) = if square {
        if size.0 != size.1 {
            bail!("--square требует квадратный размер иконки, например 32x32");
        }
        let count = u32::try_from(sources.len()).context("Слишком много иконок")?;
        let side = count.isqrt() + u32::from(count.isqrt().pow(2) < count);
        let padded = side.checked_mul(side).context("Слишком много иконок")?;
        (padded as usize, side)
    } else {
        (sources.len(), lines)
    };
    let (width, height, columns) = layout(count, size, lines, gap)?;
    let mut options = usvg::Options::default();
    options.fontdb_mut().load_system_fonts();
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let mut atlas =
        tiny_skia::Pixmap::new(width, height).context("Не удалось выделить память для атласа")?;
    for (index, source) in sources.iter().enumerate() {
        let cell = cell(&load_source(source)?, size, mode, &options)
            .with_context(|| format!("Иконка {}: {source}", index + 1))?;
        let index = index as u32;
        let x = u64::from(index % columns) * (u64::from(size.0) + u64::from(gap));
        let y = u64::from(index / columns) * (u64::from(size.1) + u64::from(gap));
        atlas.draw_pixmap(
            x as i32,
            y as i32,
            cell.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }
    Ok((encode_pixmap(&atlas, Format::Png)?, width, height))
}

pub(super) fn run(args: Vec<String>) -> Result<()> {
    if args.first().is_some_and(|a| a == "--help" || a == "-h") {
        println!(
            "svg-utils atlas [ИСТОЧНИКИ...] [ОПЦИИ]

  Источники — папки, файлы SVG/PNG, HTTP(S)-ссылки или SVG-код.
  Папки читаются без подпапок, в порядке имён. Без аргументов — диалог.

  -i, --input PATH   Добавить источник (можно повторять)
  -s, --size SIZE    Размер ячейки, например 32 или 64x32 (32x32)
      --mode MODE    svg+png (по умолчанию), svg или png
      --square       Квадратная сетка для квадратных ячеек
      --lines N      Число рядов (1), несовместимо с --square
      --gap N        Прозрачный промежуток в пикселях (0)
      --lua          Сохранить рядом таблицу имён и индексов с 1
  -o, --output PATH  Выходной PNG (atlas.png)

  svg-utils atlas icons/ --square --lua -o ui.png
  svg-utils atlas a.svg b.png -s 64 --gap 2 -o pair.png"
        );
        return Ok(());
    }
    if args.is_empty() {
        return interactive();
    }
    let mut sources = Vec::new();
    let mut mode = None;
    let (mut size, mut lines, mut gap, mut output) = (None, None, None, None);
    let mut args = args.into_iter();
    let mut positional = false;
    let mut square = false;
    let mut lua = false;
    while let Some(arg) = args.next() {
        if !positional && arg == "--" {
            positional = true;
            continue;
        }
        if !positional && arg == "--lua" {
            if lua {
                bail!("Аргумент --lua указан повторно");
            }
            lua = true;
            continue;
        }
        if !positional && arg == "--square" {
            if square {
                bail!("Аргумент --square указан повторно");
            }
            square = true;
            continue;
        }
        if !positional && arg.starts_with('-') {
            let (flag, inline) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(k, v)| (k, Some(v)));
            if !matches!(
                flag,
                "-i" | "--input"
                    | "-s"
                    | "--size"
                    | "--lines"
                    | "--gap"
                    | "--mode"
                    | "-o"
                    | "--output"
            ) {
                bail!("Неизвестный аргумент атласа {flag}. Справка: atlas --help");
            }
            let value = inline
                .map(str::to_owned)
                .or_else(|| args.next())
                .filter(|v| !v.is_empty())
                .with_context(|| format!("Для {flag} требуется значение"))?;
            let slot = match flag {
                "-i" | "--input" => {
                    sources.push(value);
                    continue;
                }
                "-s" | "--size" => &mut size,
                "--lines" => &mut lines,
                "--gap" => &mut gap,
                "--mode" => &mut mode,
                _ => &mut output,
            };
            if slot.replace(value).is_some() {
                bail!("Аргумент {flag} указан повторно");
            }
        } else {
            sources.push(arg);
        }
    }
    let size = parse_size(size.as_deref().unwrap_or("32x32"))?;
    if square && lines.is_some() {
        bail!("--square нельзя сочетать с --lines");
    }
    let lines = number(lines.as_deref().unwrap_or("1"), "lines")?;
    let gap = number(gap.as_deref().unwrap_or("0"), "gap")?;
    let path = output_path(output.as_deref().unwrap_or("atlas.png"), Format::Png)?;
    let mode = Mode::parse(mode.as_deref().unwrap_or("svg+png"))?;
    let sources = expand(sources, mode)?;
    let table_path = path.with_extension("lua");
    if path.try_exists()? || (lua && table_path.try_exists()?) {
        bail!("Выходной файл уже существует. Выберите другое имя через -o");
    }
    let (data, width, height) = build(&sources, size, lines, gap, square, mode)?;
    let table = if lua {
        Some(lua_table(&sources, &path, size, (width, height), gap)?)
    } else {
        None
    };
    write_output(&path, &data)?;
    if let Some(table) = table {
        write_output(&table_path, table.as_bytes())
            .with_context(|| format!("PNG уже сохранён в {}", path.display()))?;
        println!("Lua: {}", table_path.display());
    }
    println!(
        "Готово: {} ({width}x{height}, PNG, иконок: {})",
        path.display(),
        sources.len()
    );
    Ok(())
}

fn interactive() -> Result<()> {
    let mut input = io::stdin().lock();
    println!(
        "PNG-атлас: введите по одному пути к папке, SVG/PNG или URL на строку. Пустая строка завершает список."
    );
    let mut sources = Vec::new();
    loop {
        let source = prompt(&mut input, "Источник > ")?;
        if source.trim().is_empty() {
            if sources.is_empty() {
                println!("Добавьте хотя бы одну иконку.");
                continue;
            }
            break;
        }
        sources.push(source.trim().trim_matches('"').to_owned());
    }
    let sources = expand(sources, Mode::Mixed)?;
    let size = choose_size(&mut input, Format::Png)?;
    let (lines, gap) = loop {
        let result = (|| -> Result<_> {
            let lines = prompt(&mut input, "Число рядов (lines) [1]: ")?;
            let gap = prompt(&mut input, "Отступ в пикселях (gap) [0]: ")?;
            let lines = number(
                if lines.trim().is_empty() {
                    "1"
                } else {
                    lines.trim()
                },
                "lines",
            )?;
            let gap = number(
                if gap.trim().is_empty() {
                    "0"
                } else {
                    gap.trim()
                },
                "gap",
            )?;
            layout(sources.len(), size, lines, gap)?;
            Ok((lines, gap))
        })();
        match result {
            Ok(value) => break value,
            Err(error) => {
                if input.fill_buf()?.is_empty() {
                    return Err(error);
                }
                eprintln!("Ошибка: {error:#}");
            }
        }
    };
    let (data, width, height) = build(&sources, size, lines, gap, false, Mode::Mixed)?;
    let path = save(&mut input, &data, Format::Png)?;
    println!("Готово: {} ({width}x{height}, PNG)", path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dimensions_and_limits() {
        assert_eq!(layout(8, (512, 512), 1, 0).unwrap(), (4096, 512, 8));
        assert_eq!(layout(8, (512, 512), 4, 0).unwrap(), (1024, 2048, 2));
        assert_eq!(layout(5, (10, 20), 2, 3).unwrap(), (36, 43, 3));
        for (count, lines, gap) in [(0, 1, 0), (2, 0, 0), (2, 3, 0), (8, 1, u32::MAX)] {
            assert!(layout(count, (512, 512), lines, gap).is_err());
        }
        assert!(layout(100, (512, 512), 1, 0).is_err());
        assert_eq!(layout(1, (1, 1), 1, u32::MAX).unwrap(), (1, 1, 1));
    }
}
