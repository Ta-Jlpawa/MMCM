fn main() {
    // 图标变化时重新生成 Windows 资源并链接 EXE。
    println!("cargo:rerun-if-changed=icons/icon.ico");
    // 原生启动与 ZIP 清单共用受版本控制的运行时条件。
    let policy = "../release/standard.json";
    println!("cargo:rerun-if-changed={policy}");
    let value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(policy).expect("读取标准版配置失败"))
            .expect("标准版配置格式无效");
    for (field, variable) in [
        ("minimumWebview2Version", "MMCM_MIN_WEBVIEW2"),
        ("runtimeDownloadUrl", "MMCM_WEBVIEW2_URL"),
    ] {
        let text = value[field].as_str().expect("标准版配置缺少运行时条件");
        assert!(!text.contains(['\r', '\n']), "运行时条件不能含换行");
        println!("cargo:rustc-env={variable}={text}");
    }
    tauri_build::build();
}
