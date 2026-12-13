use mmcm_core::{application::library::LibraryService, domain::*};
use tauri::{State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

pub(crate) fn authorize(window: &WebviewWindow) -> Result<(), CommandError> {
    if window.label() == "main" {
        Ok(())
    } else {
        Err(CommandError::new("unauthorized", "无权调用此命令"))
    }
}
#[tauri::command]
pub async fn library_instance_summary(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
) -> Result<InstanceDirectorySnapshot, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.instance_summary().map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_group_details(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    id: String,
) -> Result<Option<ModGroup>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.group_details(&id).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_recent_record(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    id: String,
) -> Result<Option<AppendRecord>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.recent_record(&id).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_icons(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    hashes: Vec<String>,
) -> Result<std::collections::BTreeMap<String, Option<Vec<u8>>>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.icons(&hashes).map_err(CommandError::from))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_minecraft_matches(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    version: String,
) -> Result<Vec<String>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .minecraft_matches(&version)
            .map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_catalog(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    refresh: bool,
) -> Result<LibraryCatalog, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.catalog(refresh).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_preview(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    intent: LibraryIntent,
) -> Result<LibraryPreview, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.preview(intent).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_execute(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    id: String,
    force: bool,
) -> Result<LibraryOutcome, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.execute(&id, force).map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_instance_files(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    id: String,
    refresh: Option<bool>,
) -> Result<Vec<InstanceFile>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .instance_files_refresh(&id, refresh.unwrap_or(false))
            .map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_instance_counts(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    ids: Option<Vec<String>>,
) -> Result<std::collections::BTreeMap<String, Option<usize>>, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .instance_counts_selected(ids.as_deref())
            .map_err(CommandError::from)
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_detect(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    path: String,
) -> Result<InstanceEnvironment, CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.detect(&path).map_err(CommandError::from))
        .await
        .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_locations(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
) -> Result<(String, Vec<String>), CommandError> {
    authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        Ok((
            service.library_directory().map_err(CommandError::from)?,
            service.residuals().map_err(CommandError::from)?,
        ))
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_pick(
    window: WebviewWindow,
    directory: bool,
) -> Result<Vec<String>, CommandError> {
    authorize(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        let picker = window.dialog().file().set_parent(&window);
        let selected = if directory {
            picker.blocking_pick_folder().into_iter().collect()
        } else {
            picker
                .add_filter(
                    &crate::language::text("native.modFiles"),
                    &["jar", "disabled"],
                )
                .blocking_pick_files()
                .unwrap_or_default()
        };
        selected
            .into_iter()
            .map(|p| {
                p.into_path()
                    .map(|v| v.to_string_lossy().into_owned())
                    .map_err(|e| CommandError::new("invalidPath", e.to_string()))
            })
            .collect()
    })
    .await
    .map_err(CommandError::internal)?
}
#[tauri::command]
pub async fn library_open_folder(
    window: WebviewWindow,
    service: State<'_, LibraryService>,
    id: Option<String>,
    mods: bool,
) -> Result<(), CommandError> {
    authorize(&window)?;
    let folder = service
        .folder(id.as_deref(), mods)
        .map_err(CommandError::from)?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let windows = std::env::var_os("WINDIR").ok_or_else(|| "系统目录不可用".to_owned())?;
        std::process::Command::new(std::path::PathBuf::from(windows).join("explorer.exe"))
            .arg(folder)
            .creation_flags(0x08000000)
            .spawn()
            .map_err(CommandError::from)?;
    }
    #[cfg(not(windows))]
    {
        let _ = folder;
        return Err("当前仅支持 Windows 文件夹打开".into());
    }
    Ok(())
}
