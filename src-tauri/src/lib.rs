use mmcm_core::{
    application::bootstrap,
    domain::{BootstrapInfo, CommandError},
};
use tauri::{Manager, State, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
mod library;
use mmcm_core::application::config_editor::{
    ConfigEditor, Request as EditorRequest, Response as EditorResponse,
};
#[tauri::command]
async fn config_editor(
    window: WebviewWindow,
    service: State<'_, ConfigEditor>,
    request: EditorRequest,
) -> Result<EditorResponse, CommandError> {
    library::authorize(&window)?;
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.handle(request))
        .await
        .map_err(CommandError::internal)?
}
mod migration;
mod modpacks;
use mmcm_core::application::modpacks::session::PackService;
use modpacks::*;
mod online;
use library::*;
use migration::*;
use online::*;
mod language;
pub mod runtime_policy;

static EXIT_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const DEFAULT_WINDOW_SIZE: (f64, f64) = (1100.0, 740.0);
const MIN_WINDOW_SIZE: (f64, f64) = (760.0, 540.0);

#[tauri::command]
fn bootstrap_info(
    window: WebviewWindow,
    state: State<'_, BootstrapInfo>,
) -> Result<BootstrapInfo, CommandError> {
    if window.label() != "main" {
        return Err(CommandError::new("unauthorized", "无权调用此命令"));
    }
    Ok(state.inner().clone())
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // 系统运行时与数据根均在创建 WebView 前检查。
    let version = tauri::webview_version().map_err(|error| {
        runtime_policy::RuntimeRequirementError(format!(
            "系统 WebView2 不可用，请安装或修复官方运行时后重试。{error}"
        ))
    })?;
    runtime_policy::validate_version(&version)?;
    let (paths, info) = bootstrap(&std::env::current_exe()?).map_err(|error|format!("程序数据目录无法初始化。请将 MMCM 完整目录移动到可写位置后重试；不会自动改存系统用户目录。\n{error}"))?;
    let library = mmcm_core::application::library::LibraryService::open(paths.clone())?;
    let online = mmcm_core::application::library::online::OnlineService::open(library.clone())?;
    let migration =
        mmcm_core::application::library::migration::MigrationService::new(library.clone());
    let packs = PackService::new(library.clone(), online.clone());
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(info)
        .manage(ConfigEditor::new(library.clone()))
        .manage(library)
        .manage(online)
        .manage(packs)
        .manage(migration)
        .invoke_handler(tauri::generate_handler![
            bootstrap_info,
            language::language_catalog,
            language::language_resource,
            language::language_save,
            config_editor,
            pack_pick,
            pack_inspect,
            pack_entries,
            pack_estimate,
            pack_defaults,
            pack_execute,
            pack_snapshot,
            pack_respond,
            pack_cancel,
            pack_release,
            migration_discover,
            migration_estimate,
            migration_prepare,
            migration_execute,
            migration_progress,
            migration_cancel,
            migration_release,
            online_session,
            online_progress,
            online_start,
            online_action,
            online_dismiss,
            online_information,
            platform_settings,
            download_sources,
            download_sources_save,
            platform_key_save,
            platform_key_validate,
            library_catalog,
            library_instance_summary,
            library_group_details,
            library_recent_record,
            library_minecraft_matches,
            library_icons,
            library_preview,
            library_execute,
            library_instance_files,
            library_instance_counts,
            library_detect,
            library_locations,
            library_pick,
            library_open_folder
        ])
        .on_window_event(|window, event| {
            if window.label() == "main"
                && let tauri::WindowEvent::CloseRequested { api, .. } = event
            {
                api.prevent_close();
                if window.app_handle().state::<ConfigEditor>().is_open() {
                    use tauri::Emitter;
                    let _ = window.emit("config-editor-close", ());
                    return;
                }
                if window
                    .app_handle()
                    .state::<mmcm_core::application::library::LibraryService>()
                    .deleting_instance()
                {
                    use tauri::Emitter;
                    let _ = window.emit("instance-delete-close-blocked", ());
                    return;
                }
                if window
                    .app_handle()
                    .state::<mmcm_core::application::library::migration::MigrationService>()
                    .blocks_exit()
                {
                    use tauri::Emitter;
                    let _ = window.emit("migration-close-blocked", ());
                    return;
                }
                if EXIT_REQUESTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                    return;
                }
                let app = window.app_handle().clone();
                let service = app
                    .state::<mmcm_core::application::library::online::OnlineService>()
                    .inner()
                    .clone();
                let packs = app.state::<PackService>().inner().clone();
                std::thread::spawn(move || {
                    if let Err(e) = packs.shutdown() {
                        EXIT_REQUESTED.store(false, std::sync::atomic::Ordering::SeqCst);
                        show_startup_error(&format!(
                            "整合包清理需要处理：{}\n{}",
                            e.message,
                            e.residuals.join("\n")
                        ));
                        return;
                    }
                    if let Err(error) = service.shutdown() {
                        show_startup_error(&format!("清理操作失败：{error}"));
                    }
                    app.exit(0);
                });
            }
        })
        .setup(move |app| {
            let window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title("MMCM")
                    .inner_size(DEFAULT_WINDOW_SIZE.0, DEFAULT_WINDOW_SIZE.1)
                    .min_inner_size(MIN_WINDOW_SIZE.0, MIN_WINDOW_SIZE.1)
                    .resizable(true)
                    .decorations(false)
                    .transparent(true)
                    .background_color(tauri::window::Color(0, 0, 0, 0))
                    .devtools(false)
                    .zoom_hotkeys_enabled(false)
                    .data_directory(paths.webview())
                    .build()
                    .map_err(|error| {
                        runtime_policy::RuntimeRequirementError(format!(
                            "主窗口无法创建，请检查 WebView2 和程序目录可写性后重试。{error}"
                        ))
                    })?;
            #[cfg(windows)]
            {
                let target = window.clone();
                window.with_webview(move |webview| {
                    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
                    use windows_core::Interface;
                    // 禁用网页菜单与浏览器快捷键，复制粘贴和列表导航仍可用。
                    let result = unsafe {
                        webview
                            .controller()
                            .CoreWebView2()
                            .and_then(|core| core.Settings())
                            .and_then(|settings| {
                                settings.SetAreDefaultContextMenusEnabled(false)?;
                                settings
                                    .cast::<ICoreWebView2Settings3>()?
                                    .SetAreBrowserAcceleratorKeysEnabled(false)
                            })
                    };
                    if result.is_err() {
                        show_startup_error(
                            "无法设置桌面交互策略，请检查 WebView2 运行时后重新启动 MMCM。",
                        );
                        let _ = target.close();
                    }
                })?;
            }
            Ok(())
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

pub fn report_startup_error(error: &(dyn std::error::Error + 'static)) {
    if let Some(runtime) = error.downcast_ref::<runtime_policy::RuntimeRequirementError>() {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::{
                Shell::ShellExecuteW,
                WindowsAndMessaging::{IDYES, MB_ICONERROR, MB_YESNO, MessageBoxW, SW_SHOWNORMAL},
            };
            let title: Vec<u16> =
                format!("{}\0", language::text("startup.mmcmRuntimeRequirements"))
                    .encode_utf16()
                    .collect();
            let body = language::text("startup.runtimePrompt")
                .replace("{runtime}", &language::diagnostic(&runtime.to_string()));
            let message: Vec<u16> = format!("{body}\0").encode_utf16().collect();
            // 仅在用户点击“是”后打开官方页面，不调用安装器。
            unsafe {
                if MessageBoxW(
                    std::ptr::null_mut(),
                    message.as_ptr(),
                    title.as_ptr(),
                    MB_YESNO | MB_ICONERROR,
                ) == IDYES
                {
                    let url: Vec<u16> = format!("{}\0", runtime_policy::DOWNLOAD_URL)
                        .encode_utf16()
                        .collect();
                    let open: Vec<u16> = "open\0".encode_utf16().collect();
                    if ShellExecuteW(
                        std::ptr::null_mut(),
                        open.as_ptr(),
                        url.as_ptr(),
                        std::ptr::null(),
                        std::ptr::null(),
                        SW_SHOWNORMAL,
                    ) as isize
                        <= 32
                    {
                        show_startup_error(&format!(
                            "无法打开浏览器，请手动访问 {}",
                            runtime_policy::DOWNLOAD_URL
                        ));
                    }
                }
            }
        }
        #[cfg(not(windows))]
        show_startup_error(&runtime.to_string());
    } else {
        show_startup_error(&format!(
            "{error}\n\n请完整解压到可写目录并保留 data/，不要从压缩软件内运行单个 EXE。"
        ));
    }
}

// 启动失败时使用原生提示，不依赖尚未创建的网页。
pub fn show_startup_error(message: &str) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let title: Vec<u16> = format!("{}\0", language::text("startup.mmcmStartupFailed"))
            .encode_utf16()
            .collect();
        let message = language::diagnostic(message);
        let message: Vec<u16> = format!("{message}\0").encode_utf16().collect();
        // 字符串以空字符结尾，指针在系统调用期间保持有效。
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                title.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
    #[cfg(not(windows))]
    eprintln!("MMCM 启动失败：{message}");
}
