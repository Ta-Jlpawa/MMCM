use mmcm_core::{
    application::instances::{InstanceError, InstanceService},
    domain::*,
};
use std::path::Path;
use tauri::{State, WebviewWindow, ipc::Channel};
use tauri_plugin_dialog::DialogExt;

fn authorize(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("UNAUTHORIZED_WINDOW".into())
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, InstanceError> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|_| "TASK_FAILED".to_owned())?
        .map_err(|error| error.code().to_owned())
}

#[tauri::command]
pub async fn instance_list(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
) -> Result<Vec<InstanceRecord>, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.list()).await
}

#[tauri::command]
pub async fn instance_add(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    path: String,
    name: String,
) -> Result<InstanceRecord, String> {
    authorize(&window)?;
    if path.len() > 32768 {
        return Err("INVALID_INPUT".into());
    }
    let service = service.inner().clone();
    blocking(move || service.add(Path::new(&path), &name)).await
}

#[tauri::command]
pub async fn instance_pick(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
) -> Result<Option<InstanceRecord>, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    // 目录选择只通过业务命令开放，前端没有通用文件系统插件权限。
    tauri::async_runtime::spawn_blocking(move || {
        let Some(folder) = window
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(&crate::language::text(
                "native.chooseTheGameFolderContainingModsAnd",
            ))
            .blocking_pick_folder()
        else {
            return Ok(None);
        };
        let path = folder.into_path().map_err(|_| "INVALID_INPUT".to_owned())?;
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("游戏实例");
        service
            .add(&path, name)
            .map(Some)
            .map_err(|error| error.code().to_owned())
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}

#[tauri::command]
pub async fn instance_update(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    name: String,
    environment: InstanceEnvironment,
) -> Result<InstanceRecord, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.update(&id, &name, environment)).await
}

#[tauri::command]
pub async fn instance_remove(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
) -> Result<(), String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.remove(&id)).await
}

#[tauri::command]
pub async fn scan_start(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    on_finished: Channel<ScanTask>,
) -> Result<ScanTask, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    // 通道只发送一次终态；进度查询读取合并后的最新值，不积压每个文件的消息。
    blocking(move || {
        service.start_scan(&id, move |task| {
            let _ = on_finished.send(task);
        })
    })
    .await
}

#[tauri::command]
pub fn scan_status(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
) -> Result<ScanTask, String> {
    authorize(&window)?;
    service.task(&id).map_err(|error| error.code().into())
}

#[tauri::command]
pub fn scan_cancel(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
) -> Result<bool, String> {
    authorize(&window)?;
    service.cancel(&id).map_err(|error| error.code().into())
}

#[tauri::command]
pub async fn mod_list(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    search: String,
    offset: u32,
    limit: u32,
    filter: Option<ModListFilter>,
) -> Result<ModPage, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || {
        service.mods_filtered(&id, &search, offset, limit, &filter.unwrap_or_default())
    })
    .await
}

#[tauri::command]
pub async fn mod_detail(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    artifact: String,
) -> Result<ModArtifact, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.mod_detail(&id, &artifact)).await
}

#[tauri::command]
pub async fn config_list(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    search: String,
    offset: u32,
    limit: u32,
) -> Result<ConfigPage, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.configs(&id, &search, offset, limit)).await
}

#[tauri::command]
pub async fn config_detail(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    document: String,
) -> Result<ConfigInspection, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.config_detail(&id, &document)).await
}

#[tauri::command]
pub async fn scan_report(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
) -> Result<Option<ScanReport>, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.report(&id)).await
}

#[tauri::command]
pub async fn config_preview(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    document: String,
    expected_sha256: String,
    edits: Vec<ConfigEdit>,
) -> Result<ConfigPatchPreview, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    blocking(move || service.preview_config(&id, &document, &expected_sha256, &edits)).await
}
