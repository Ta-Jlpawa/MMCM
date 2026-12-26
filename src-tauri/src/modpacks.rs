use mmcm_core::{application::modpacks::session::PackService, domain::*};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

fn authorized(
    window: &WebviewWindow,
    state: &State<'_, PackService>,
) -> Result<PackService, CommandError> {
    super::library::authorize(window)?;
    Ok(state.inner().clone())
}
// 这里只生成对话框建议名，目录和实际输出路径仍由原生选择器确认。
fn output_name(name: &str, version: &str, ext: &str) -> String {
    fn part(value: &str, limit: usize) -> String {
        let mut left = limit;
        value
            .trim()
            .chars()
            .take_while(|ch| {
                let Some(n) = left.checked_sub(ch.len_utf16()) else {
                    return false;
                };
                left = n;
                true
            })
            .map(|ch| {
                if ch.is_control() || r#"<>:"/\|?*"#.contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect::<String>()
            .trim_end_matches([' ', '.'])
            .to_owned()
    }
    let version = part(version, 96);
    let mut stem = part(name, 240 - version.encode_utf16().count());
    if stem.is_empty() {
        stem.push_str("modpack");
    }
    if !version.is_empty() {
        stem.push('_');
        stem.push_str(&version);
    }
    let prefix = stem
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    if matches!(
        prefix.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || prefix
        .strip_prefix("COM")
        .or_else(|| prefix.strip_prefix("LPT"))
        .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
    {
        stem.insert(0, '_');
    }
    format!("{stem}.{ext}")
}

#[tauri::command]
pub async fn pack_pick(
    window: WebviewWindow,
    state: State<'_, PackService>,
    kind: PackPicker,
    format: Option<PackFormat>,
    name: Option<String>,
    version: Option<String>,
) -> Result<Option<PackSelection>, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let picker = window.dialog().file().set_parent(&window);
        let ext = if format == Some(PackFormat::Curseforge) {
            "zip"
        } else {
            "mrpack"
        };
        let selected = match kind {
            PackPicker::Import => picker
                .add_filter(&crate::language::text("native.modpack"), &["mrpack", "zip"])
                .blocking_pick_file(),
            PackPicker::Java => picker
                .add_filter(&crate::language::text("native.javaExecutable"), &["exe"])
                .blocking_pick_file(),
            PackPicker::Replacement => picker.blocking_pick_file(),
            PackPicker::Output => picker
                .add_filter(&crate::language::text("native.modpack"), &[ext])
                .set_file_name(output_name(
                    name.as_deref().unwrap_or_default(),
                    version.as_deref().unwrap_or_default(),
                    ext,
                ))
                .blocking_save_file(),
        };
        selected
            .map(|file| {
                let path = file
                    .into_path()
                    .map_err(|e| CommandError::new("invalidPath", e.to_string()))?;
                if kind == PackPicker::Java
                    && !path
                        .file_name()
                        .is_some_and(|v| v.eq_ignore_ascii_case("java.exe"))
                {
                    return Err(CommandError::new(
                        "invalidPath",
                        "请选择 Java 运行时的 java.exe",
                    ));
                }
                if kind == PackPicker::Output {
                    if !path
                        .extension()
                        .is_some_and(|v| v.eq_ignore_ascii_case(ext))
                    {
                        return Err(CommandError::new(
                            "invalidPath",
                            format!("输出文件需要 .{ext} 扩展名"),
                        ));
                    }
                }
                service.selection(kind, path)
            })
            .transpose()
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn pack_inspect(
    window: WebviewWindow,
    state: State<'_, PackService>,
    request: PackInspectRequest,
) -> Result<PackInspection, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || service.inspect(request))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn pack_entries(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
    parent: String,
    offset: usize,
    limit: usize,
) -> Result<PackEntryPage, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || service.page(&id, &parent, offset, limit))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn pack_defaults(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
) -> Result<Vec<String>, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || service.defaults(&id))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub fn pack_execute(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
    options: PackExecuteOptions,
) -> Result<PackProgress, CommandError> {
    authorized(&window, &state)?.execute(&id, options)
}
#[tauri::command]
pub fn pack_snapshot(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
) -> Result<PackProgress, CommandError> {
    authorized(&window, &state)?.snapshot(&id)
}
#[tauri::command]
pub fn pack_respond(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
    revision: u32,
    decision: PackDecision,
) -> Result<(), CommandError> {
    authorized(&window, &state)?.respond(&id, revision, decision)
}
#[tauri::command]
pub fn pack_cancel(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
) -> Result<(), CommandError> {
    authorized(&window, &state)?.cancel(&id)
}
#[tauri::command]
pub async fn pack_release(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
) -> Result<(), CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || service.release(&id))
        .await
        .map_err(CommandError::internal)?
}

#[tauri::command]
pub async fn pack_estimate(
    window: WebviewWindow,
    state: State<'_, PackService>,
    id: String,
    selected: Vec<String>,
) -> Result<PackEstimate, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || service.estimate(&id, &selected))
        .await
        .map_err(CommandError::internal)?
}

#[cfg(test)]
mod tests {
    use super::output_name;

    #[test]
    fn suggests_pack_name_and_version_without_directories() {
        assert_eq!(
            output_name(" 我的整合包 ", " 1.2.0-beta ", "mrpack"),
            "我的整合包_1.2.0-beta.mrpack"
        );
        assert_eq!(output_name("Pack", "2", "zip"), "Pack_2.zip");
        assert_eq!(
            output_name(r"C:\Folder/X", "1:2?", "zip"),
            "C__Folder_X_1_2_.zip"
        );
        assert_eq!(output_name("nul.test", "3", "zip"), "_nul.test_3.zip");
        let long = output_name(&"🐈".repeat(256), "1.0", "mrpack");
        assert!(long.encode_utf16().count() <= 255 && long.ends_with("_1.0.mrpack"));
    }
}
