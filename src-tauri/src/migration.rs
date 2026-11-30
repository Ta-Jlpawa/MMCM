use mmcm_core::{application::library::migration::MigrationService, domain::*};
use tauri::{State, WebviewWindow};
fn authorize(window: &WebviewWindow) -> Result<(), CommandError> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(CommandError::new("unauthorized", "无权调用此命令"))
    }
}
#[tauri::command]
pub async fn migration_discover(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
    source_id: String,
    root: MigrationRoot,
) -> Result<MigrationDiscovery, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .discover(&source_id, root)
            .map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn migration_estimate(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
    request: MigrationRequest,
) -> Result<MigrationEstimate, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.estimate(request).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn migration_prepare(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
    request: MigrationRequest,
) -> Result<MigrationPreview, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.prepare(request).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn migration_execute(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
    id: String,
    replace: bool,
) -> Result<MigrationOutcome, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.execute(&id, replace).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub fn migration_progress(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
) -> Result<MigrationProgress, CommandError> {
    authorize(&window)?;
    Ok(service.progress())
}
#[tauri::command]
pub fn migration_cancel(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
) -> Result<(), CommandError> {
    authorize(&window)?;
    service.cancel();
    Ok(())
}
#[tauri::command]
pub fn migration_release(
    window: WebviewWindow,
    service: State<'_, MigrationService>,
    id: String,
) -> Result<(), CommandError> {
    authorize(&window)?;
    service.release(&id).map_err(CommandError::from)
}
