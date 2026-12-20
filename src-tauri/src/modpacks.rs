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
#[tauri::command]
pub async fn pack_pick(
    window: WebviewWindow,
    state: State<'_, PackService>,
    kind: PackPicker,
    format: Option<PackFormat>,
) -> Result<Option<PackSelection>, CommandError> {
    let service = authorized(&window, &state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let picker = window.dialog().file().set_parent(&window);
        let selected = match kind {
            PackPicker::Import => picker
                .add_filter(&crate::language::text("native.modpack"), &["mrpack", "zip"])
                .blocking_pick_file(),
            PackPicker::Java => picker
                .add_filter(&crate::language::text("native.javaExecutable"), &["exe"])
                .blocking_pick_file(),
            PackPicker::Replacement => picker.blocking_pick_file(),
            PackPicker::Output => {
                let ext = if format == Some(PackFormat::Curseforge) {
                    "zip"
                } else {
                    "mrpack"
                };
                picker
                    .add_filter(&crate::language::text("native.modpack"), &[ext])
                    .set_file_name(format!("modpack.{ext}"))
                    .blocking_save_file()
            }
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
                    let ext = if format == Some(PackFormat::Curseforge) {
                        "zip"
                    } else {
                        "mrpack"
                    };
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
