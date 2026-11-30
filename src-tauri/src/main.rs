#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(error) = mmcm_desktop::run() {
        mmcm_desktop::report_startup_error(error.as_ref());
        std::process::exit(1);
    }
}
