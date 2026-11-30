use std::{fs, path::Path};

use mmcm_core::{
    adapters::config::MAX_CONFIG_BYTES,
    application::{
        bootstrap,
        transactions::{TransactionOptions, TransactionService},
    },
    domain::ConfigEdit,
    storage::GameDirectory,
};

// 研发入口采用显式命令与源指纹，不向桌面前端开放任意路径写入能力。
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments: Vec<_> = std::env::args().skip(1).collect();
    let usage = "用法：preview/apply <程序目录> <实例目录> <配置相对路径> <修改清单.json> [已预览的源SHA256]；restore-preview/restore <程序目录> <操作ID> [已预览的源SHA256]；pending/history/discard <程序目录> [操作ID]";
    let Some(command) = arguments.first().map(String::as_str) else {
        return Err(usage.into());
    };
    let valid = match command {
        "preview" => arguments.len() == 5,
        "apply" => arguments.len() == 6,
        "restore-preview" | "discard" => arguments.len() == 3,
        "restore" => arguments.len() == 4,
        "pending" | "history" => arguments.len() == 2,
        _ => false,
    };
    if !valid {
        return Err(usage.into());
    }
    let program_root = Path::new(&arguments[1]);
    if !program_root.is_absolute() {
        return Err("程序目录必须为绝对路径".into());
    }
    let (paths, _) = bootstrap(&program_root.join("MMCM.exe"))?;
    let service = TransactionService::open(paths)?;
    let result = match command {
        "preview" | "apply" => {
            let root = GameDirectory::open(Path::new(&arguments[2]))?;
            if fs::metadata(&arguments[4])?.len() > MAX_CONFIG_BYTES as u64 {
                return Err("修改清单超过预算".into());
            }
            let edits: Vec<ConfigEdit> = serde_json::from_slice(&fs::read(&arguments[4])?)?;
            let plan = service.prepare_patch(&root, Path::new(&arguments[3]), &edits)?;
            if command == "preview" {
                serde_json::to_value(plan.preview())?
            } else {
                if arguments[5] != plan.preview().source_sha256 {
                    return Err("源指纹与预览不一致，请重新生成预览".into());
                }
                serde_json::to_value(service.commit(&plan, &mut TransactionOptions::default())?)?
            }
        }
        "restore-preview" | "restore" => {
            let plan = service.prepare_restore(&arguments[2])?;
            if command == "restore-preview" {
                serde_json::to_value(plan.preview())?
            } else {
                if arguments[3] != plan.preview().source_sha256 {
                    return Err("源指纹与恢复预览不一致".into());
                }
                serde_json::to_value(service.commit(&plan, &mut TransactionOptions::default())?)?
            }
        }
        "pending" => serde_json::to_value(service.inspect_pending()?)?,
        "history" => serde_json::to_value(service.history(100)?)?,
        "discard" => serde_json::to_value(service.discard_unapplied(&arguments[2])?)?,
        _ => return Err(usage.into()),
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    Ok(())
}
