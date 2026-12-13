use std::{env, fs, path::PathBuf};

fn main() {
    // 编译时校验核心使用的消息键，保留旧接口所需的默认文本及 format! 参数检查。
    let path = "../../src/lib/i18n/locales/zh-CN.json";
    println!("cargo:rerun-if-changed={path}");
    let catalog: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut rules = String::from("macro_rules! ui_text {\n");
    for namespace in ["errors", "backend", "progress", "startup", "native"] {
        for (name, value) in catalog[namespace].as_object().unwrap() {
            let Some(template) = value.as_str() else {
                continue;
            };
            rules.push_str(&format!(
                "(\"{namespace}.{name}\") => {{ {template:?} }};\n"
            ));
        }
    }
    rules.push_str("}\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ui_text.rs"),
        rules,
    )
    .unwrap();
}
