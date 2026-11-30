use std::{fs, path::Path};

use mmcm_core::{
    adapters::config::{MAX_CONFIG_BYTES, format_for_path, inspect, preview_patch},
    domain::ConfigEdit,
};

// 研发入口只读取显式选择的文件，将检查或候选结果输出到标准输出。
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<_> = std::env::args_os().skip(1).collect();
    if !(1..=2).contains(&arguments.len()) {
        return Err(
            "用法：cargo run -p mmcm-core --example inspect-config -- <配置文件> [修改清单.json]"
                .into(),
        );
    }
    let path = Path::new(&arguments[0]);
    if fs::metadata(path)?.len() > MAX_CONFIG_BYTES as u64 {
        return Err("配置文件超过 5 MiB 研发入口预算".into());
    }
    let bytes = fs::read(path)?;
    let format = format_for_path(path);
    if let Some(edits) = arguments.get(1) {
        if fs::metadata(edits)?.len() > MAX_CONFIG_BYTES as u64 {
            return Err("修改清单超过读取预算".into());
        }
        let edits: Vec<ConfigEdit> = serde_json::from_slice(&fs::read(edits)?)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&preview_patch(format, &bytes, &edits)?)?
        );
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(&inspect(format, &bytes))?
        );
    }
    Ok(())
}
