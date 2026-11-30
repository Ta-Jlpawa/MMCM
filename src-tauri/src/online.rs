use mmcm_core::{application::library::online::OnlineService, domain::*};
use tauri::{State, WebviewWindow};
fn authorize(window: &WebviewWindow) -> Result<(), CommandError> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(CommandError::new("unauthorized", "无权调用此命令"))
    }
}
#[tauri::command]
pub fn download_sources(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
) -> Result<DownloadSources, CommandError> {
    authorize(&window)?;
    Ok(service.download_sources())
}
#[tauri::command]
pub async fn download_sources_save(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    settings: Option<DownloadSources>,
) -> Result<DownloadSources, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.save_download_sources(settings.unwrap_or_default())
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub fn platform_settings(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
) -> Result<PlatformSettingsStatus, CommandError> {
    authorize(&window)?;
    Ok(service.platform_settings())
}
#[tauri::command]
pub async fn platform_key_save(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    key: Option<String>,
) -> Result<PlatformSettingsStatus, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.save_platform_key(key))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn platform_key_validate(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
) -> Result<PlatformSettingsStatus, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.validate_platform_key())
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub fn online_progress(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    id: String,
) -> Result<OnlineProgress, CommandError> {
    authorize(&window)?;
    service.progress(&id)
}
#[tauri::command]
pub fn online_session(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    id: String,
) -> Result<OnlineTask, CommandError> {
    authorize(&window)?;
    service.task(&id)
}
#[tauri::command]
pub fn online_start(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    request: OnlineRequest,
) -> Result<OnlineTask, CommandError> {
    authorize(&window)?;
    service.start(request)
}
#[tauri::command]
pub fn online_action(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    id: String,
    revision: u32,
    action: OnlineAction,
) -> Result<OnlineTask, CommandError> {
    authorize(&window)?;
    service.act(&id, revision, action)
}
#[tauri::command]
pub async fn online_dismiss(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    id: String,
) -> Result<(), CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.dismiss(&id))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn online_information(
    window: WebviewWindow,
    service: State<'_, OnlineService>,
    hashes: Vec<String>,
) -> Result<std::collections::BTreeMap<String, FileOnlineInfo>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.information(hashes))
        .await
        .map_err(CommandError::internal)?
}
