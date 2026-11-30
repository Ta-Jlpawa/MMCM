//! 只读取顶层声明的 PNG 图标，不扫描纹理或递归嵌套 JAR。
use std::io::{Read, Seek};
use zip::ZipArchive;

const LIMIT: usize = 256 * 1024;

fn entry<R: Read + Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    if name.starts_with('/')
        || name.contains(['\\', ':'])
        || name.split('/').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    let file = archive.by_name(name).ok()?;
    if file.size() > LIMIT as u64 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LIMIT as u64 + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= LIMIT).then_some(bytes)
}

pub(crate) fn valid_png(bytes: &[u8]) -> bool {
    if bytes.len() < 33
        || bytes.len() > LIMIT
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || &bytes[12..16] != b"IHDR"
    {
        return false;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    (1..=1024).contains(&width) && (1..=1024).contains(&height)
}

pub(crate) fn read<R: Read + Seek>(reader: R) -> Option<Vec<u8>> {
    let mut archive = ZipArchive::new(reader).ok()?;
    if archive.len() > 20000 {
        return None;
    }
    let mut candidates = Vec::new();
    if let Some(bytes) = entry(&mut archive, "fabric.mod.json")
        && let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes)
    {
        if let Some(path) = value["icon"].as_str() {
            candidates.push(path.to_owned());
        }
        if let Some(sizes) = value["icon"].as_object() {
            let mut sizes: Vec<_> = sizes
                .iter()
                .filter_map(|(size, path)| Some((size.parse::<u32>().ok()?, path.as_str()?)))
                .collect();
            // 优先选择适合列表和高 DPI 的尺寸，其他声明作为回退。
            sizes.sort_by_key(|(size, _)| {
                if *size >= 64 {
                    *size - 64
                } else {
                    1024 + 64 - *size
                }
            });
            candidates.extend(sizes.into_iter().map(|(_, path)| path.to_owned()));
        }
    }
    for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(bytes) = entry(&mut archive, name)
            && let Ok(text) = std::str::from_utf8(&bytes)
            && let Ok(document) = toml_edit::Document::parse(text)
            && let Some(mods) = document
                .get("mods")
                .and_then(toml_edit::Item::as_array_of_tables)
        {
            candidates.extend(
                mods.iter()
                    .filter_map(|m| m.get("logoFile")?.as_str().map(str::to_owned)),
            );
        }
    }
    candidates.into_iter().take(32).find_map(|path| {
        let bytes = entry(&mut archive, &path)?;
        valid_png(&bytes).then_some(bytes)
    })
}
