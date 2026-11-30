use super::*;
use serde_json::json;
pub fn parse(v: &Value) -> Result<(PackDefinition, String)> {
    if v.get("manifestType").and_then(Value::as_str) != Some("minecraftModpack")
        || v.get("manifestVersion").and_then(Value::as_u64) != Some(1)
    {
        return Err(error("unsupportedPack", "不支持的 CurseForge 整合包格式"));
    }
    let mc = v
        .get("minecraft")
        .ok_or_else(|| error("invalidPack", "缺少 Minecraft 环境"))?;
    let loaders = array(mc, "modLoaders")?;
    if loaders.len() != 1 {
        return Err(error(
            "unsupportedEnvironment",
            "首版需要且仅支持一个主加载器",
        ));
    }
    if loaders[0].get("primary").and_then(Value::as_bool) != Some(true) {
        return Err(error("invalidPack", "未声明主加载器"));
    }
    let id = string(&loaders[0], "id")?;
    let (kind, version) = if let Some(v) = id.strip_prefix("fabric-") {
        (LoaderKind::Fabric, v)
    } else if let Some(v) = id.strip_prefix("forge-") {
        (LoaderKind::Forge, v)
    } else if let Some(v) = id.strip_prefix("neoforge-") {
        (LoaderKind::NeoForge, v)
    } else {
        return Err(error("unsupportedEnvironment", "不支持的加载器"));
    };
    let environment = environment(string(mc, "version")?, kind, version)?;
    let overrides = relative(string(v, "overrides")?)?;
    let mut files = vec![];
    let mut seen = BTreeSet::new();
    for f in array(v, "files")? {
        let project = f
            .get("projectID")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0 && *n <= u32::MAX as u64)
            .ok_or_else(|| error("invalidPack", "项目 ID 无效"))?;
        let file = f
            .get("fileID")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0 && *n <= u32::MAX as u64)
            .ok_or_else(|| error("invalidPack", "文件 ID 无效"))?;
        if !seen.insert((project, file)) {
            return Err(error("packCollision", "重复的平台文件引用"));
        }
        let required = f
            .get("required")
            .and_then(Value::as_bool)
            .ok_or_else(|| error("invalidPack", "required 必须是布尔值"))?;
        files.push(PackFile {
            id: format!("curseforge:{project}:{file}"),
            path: String::new(),
            source: PackFileSource::Platform {
                reference: FileRef {
                    platform: ModPlatform::Curseforge,
                    project_id: project.to_string(),
                    file_id: file.to_string(),
                },
            },
            size: None,
            required,
            is_mod: false,
            layer: 0,
        });
    }
    Ok((
        PackDefinition {
            format: PackFormat::Curseforge,
            metadata: metadata(v, PackFormat::Curseforge)?,
            environment,
            archive_sha256: String::new(),
            files,
            warnings: vec![],
        },
        overrides,
    ))
}
pub fn write(p: &PackDefinition) -> Result<Value> {
    let env = &p.environment;
    environment(&env.minecraft, env.loader, &env.loader_version)?;
    let kind = match env.loader {
        LoaderKind::Fabric => "fabric",
        LoaderKind::Forge => "forge",
        LoaderKind::NeoForge => "neoforge",
        _ => return Err(error("unsupportedEnvironment", "不支持的加载器")),
    };
    let mut files = vec![];
    for f in &p.files {
        match &f.source {
            PackFileSource::Platform { reference }
                if reference.platform == ModPlatform::Curseforge =>
            {
                let project = reference
                    .project_id
                    .parse::<u32>()
                    .map_err(|_| error("packReference", "项目 ID 无效"))?;
                let file = reference
                    .file_id
                    .parse::<u32>()
                    .map_err(|_| error("packReference", "文件 ID 无效"))?;
                if project == 0 || file == 0 {
                    return Err(error("packReference", "平台 ID 无效"));
                }
                files.push(json!({"projectID":project,"fileID":file,"required":f.required}));
            }
            PackFileSource::Embedded { .. } => {}
            _ => {
                return Err(error(
                    "packReference",
                    "CurseForge 清单只能保存 CurseForge 固定文件引用",
                ));
            }
        }
    }
    Ok(
        json!({"manifestType":"minecraftModpack","manifestVersion":1,"name":p.metadata.name,"version":p.metadata.version,"author":p.metadata.author,"minecraft":{"version":env.minecraft,"modLoaders":[{"id":format!("{kind}-{}",env.loader_version),"primary":true}]},"files":files,"overrides":"overrides"}),
    )
}
