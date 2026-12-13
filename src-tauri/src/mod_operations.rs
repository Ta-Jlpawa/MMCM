use mmcm_core::{
    application::{instances::InstanceService, mod_operations::ModOperationService},
    domain::*,
};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
fn authorize(window: &WebviewWindow) -> Result<(), String> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err("UNAUTHORIZED_WINDOW".into())
    }
}

#[tauri::command]
pub async fn mod_pick_file(window: WebviewWindow) -> Result<Option<String>, String> {
    authorize(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        window
            .dialog()
            .file()
            .set_parent(&window)
            .add_filter(&crate::language::text("native.minecraftMods"), &["jar"])
            .blocking_pick_file()
            .map(|p| {
                p.into_path()
                    .map(|p| p.to_string_lossy().into())
                    .map_err(|_| "INVALID_JAR_SOURCE".into())
            })
            .transpose()
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub async fn mod_operation_preview(
    window: WebviewWindow,
    service: State<'_, ModOperationService>,
    request: ModOperationRequest,
) -> Result<ModOperationPreview, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.preview(request).map_err(|e| e.code().to_owned())
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub async fn mod_operation_execute(
    window: WebviewWindow,
    service: State<'_, ModOperationService>,
    id: String,
    acknowledged: Vec<String>,
    confirmed_stopped: bool,
) -> Result<FileOperationRecord, String> {
    authorize(&window)?;
    if acknowledged.len() > 128 || acknowledged.iter().any(|s| s.len() > 128) {
        return Err("INVALID_INPUT".into());
    }
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .execute(&id, &acknowledged, confirmed_stopped)
            .map_err(|e| e.code().to_owned())
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub fn mod_operation_cancel(
    window: WebviewWindow,
    service: State<'_, ModOperationService>,
    id: String,
) -> Result<bool, String> {
    authorize(&window)?;
    Ok(service.cancel(&id))
}
#[tauri::command]
pub async fn mod_operation_history(
    window: WebviewWindow,
    service: State<'_, ModOperationService>,
) -> Result<Vec<FileOperationRecord>, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.history().map_err(|e| e.code().to_owned()))
        .await
        .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub async fn mod_operation_abandon(
    window: WebviewWindow,
    service: State<'_, ModOperationService>,
    id: String,
) -> Result<(), String> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .abandon_recovery(&id)
            .map_err(|e| e.code().to_owned())
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub async fn instance_write_policy(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
    read_only: bool,
) -> Result<InstanceRecord, String> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .set_read_only(&id, read_only)
            .map_err(|e| e.code().to_owned())
    })
    .await
    .map_err(|_| "TASK_FAILED".to_owned())?
}
#[tauri::command]
pub fn instance_scan_state(
    window: WebviewWindow,
    service: State<'_, InstanceService>,
    id: String,
) -> Result<Option<ScanTask>, String> {
    authorize(&window)?;
    let instance = service.get(&id).map_err(|e| e.code().to_owned())?;
    Ok(service.latest_scan(&instance.physical_identity))
}
