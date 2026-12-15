use super::*;
use std::collections::HashSet;
use std::path::Path;

pub(super) fn expand(inputs: Vec<String>, mode: Mode) -> Result<Vec<String>> {
    let mut sources = Vec::new();
    for input in inputs {
        if !Path::new(&input).is_dir() {
            sources.push(input);
            continue;
        }
        let mut files = Vec::new();
        for entry in
            fs::read_dir(&input).with_context(|| format!("Не удалось прочитать {input}"))?
        {
            let path = entry?.path();
            let ext = path
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let allowed = match ext.as_str() {
                "svg" => !matches!(mode, Mode::Png),
                "png" => !matches!(mode, Mode::Svg),
                _ => false,
            };
            if allowed && path.is_file() {
                files.push(
                    path.into_os_string()
                        .into_string()
                        .map_err(|_| anyhow::anyhow!("Имя файла в {input} не в UTF-8"))?,
                );
            }
        }
        if files.is_empty() {
            bail!("В папке {input} нет изображений выбранного типа");
        }
        files.sort();
        sources.extend(files);
    }
    Ok(sources)
}

fn quote(value: &str) -> String {
    let mut result = String::from("'");
    for c in value.chars() {
        match c {
            '\\' | '\'' => {
                result.push('\\');
                result.push(c);
            }
            c if c.is_ascii_control() => result.push_str(&format!("\\{:03}", c as u8)),
            _ => result.push(c),
        }
    }
    result.push('\'');
    result
}

pub(super) fn lua_table(
    sources: &[String],
    path: &Path,
    size: (u32, u32),
    dimensions: (u32, u32),
    gap: u32,
) -> Result<String> {
    let absolute = std::path::absolute(path)?
        .to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/");
    let material = absolute.rsplit_once("/materials/").map_or_else(
        || absolute.rsplit('/').next().unwrap_or_default(),
        |(_, tail)| tail,
    );
    let cells = |extent: u32, cell: u32| {
        (u64::from(extent) + u64::from(gap)) / (u64::from(cell) + u64::from(gap))
    };
    let mut table = format!(
        "local atlas = {{\n    Path = {},\n    Columns = {},\n    Rows = {},\n    Width = {},\n    Height = {},\n",
        quote(material),
        cells(dimensions.0, size.0),
        cells(dimensions.1, size.1),
        size.0,
        size.1
    );
    if gap > 0 {
        table.push_str(&format!("    Gap = {gap},\n"));
    }
    table.push_str("    Icons = {\n");
    let mut seen = HashSet::new();
    for (index, source) in sources.iter().enumerate() {
        if source.trim_start().starts_with('<') {
            bail!("Для --lua сохраните SVG-код в именованный файл");
        }
        let file = if source.starts_with("https://") || source.starts_with("http://") {
            source.split(['?', '#']).next().unwrap_or_default()
        } else {
            source
        };
        let name = Path::new(file)
            .file_stem()
            .and_then(|v| v.to_str())
            .context("Не удалось определить имя для Lua")?;
        if !seen.insert(name) {
            bail!("Повторяющееся имя для Lua: {name}. Переименуйте один из файлов");
        }
        table.push_str(&format!("        [{}] = {},\n", quote(name), index + 1));
    }
    table.push_str("    },\n}\n\nreturn atlas\n");
    Ok(table)
}
