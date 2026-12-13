use super::*;
use serde_json::json;
pub fn parse(v: &Value) -> Result<(PackDefinition, String)> {
    if v.get("manifestType").and_then(Value::as_str) != Some("minecraftModpack")
        || v.get("manifestVersion").and_then(Value::as_u64) != Some(1)
    {
        return Err(error(
            "unsupportedPack",
            ui_text!("errors.unsupportedCurseForgeModpackFormat"),
        ));
    }
    let mc = v.get("minecraft").ok_or_else(|| {
        error(
            "invalidPack",
            ui_text!("errors.missingMinecraftEnvironment"),
        )
    })?;
    let loaders = array(mc, "modLoaders")?;
    if loaders.len() != 1 {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.exactlyOnePrimaryLoaderIsRequired"),
        ));
    }
    if loaders[0].get("primary").and_then(Value::as_bool) != Some(true) {
        return Err(error(
            "invalidPack",
            ui_text!("errors.noPrimaryLoaderSpecified"),
        ));
    }
    let id = string(&loaders[0], "id")?;
    let (kind, version) = if let Some(v) = id.strip_prefix("fabric-") {
        (LoaderKind::Fabric, v)
    } else if let Some(v) = id.strip_prefix("forge-") {
        (LoaderKind::Forge, v)
    } else if let Some(v) = id.strip_prefix("neoforge-") {
        (LoaderKind::NeoForge, v)
    } else {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.unsupportedLoader"),
        ));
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
            .ok_or_else(|| error("invalidPack", ui_text!("errors.invalidProjectIDDetail")))?;
        let file = f
            .get("fileID")
            .and_then(Value::as_u64)
            .filter(|n| *n > 0 && *n <= u32::MAX as u64)
            .ok_or_else(|| error("invalidPack", ui_text!("errors.invalidFileIDDetail")))?;
        if !seen.insert((project, file)) {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicatePlatformReference"),
            ));
        }
        let required = f
            .get("required")
            .and_then(Value::as_bool)
            .ok_or_else(|| error("invalidPack", ui_text!("errors.requiredMustBeBoolean")))?;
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
        _ => {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.unsupportedLoader"),
            ));
        }
    };
    let mut files = vec![];
    for f in &p.files {
        match &f.source {
            PackFileSource::Platform { reference }
                if reference.platform == ModPlatform::Curseforge =>
            {
                let project = reference.project_id.parse::<u32>().map_err(|_| {
                    error("packReference", ui_text!("errors.invalidProjectIDDetail"))
                })?;
                let file = reference
                    .file_id
                    .parse::<u32>()
                    .map_err(|_| error("packReference", ui_text!("errors.invalidFileIDDetail")))?;
                if project == 0 || file == 0 {
                    return Err(error("packReference", ui_text!("errors.invalidPlatformID")));
                }
                files.push(json!({"projectID":project,"fileID":file,"required":f.required}));
            }
            PackFileSource::Embedded { .. } => {}
            _ => {
                return Err(error(
                    "packReference",
                    ui_text!("errors.curseforgeManifestsOnlySupportPinnedCurseForgeFiles"),
                ));
            }
        }
    }
    Ok(
        json!({"manifestType":"minecraftModpack","manifestVersion":1,"name":p.metadata.name,"version":p.metadata.version,"author":p.metadata.author,"minecraft":{"version":env.minecraft,"modLoaders":[{"id":format!("{kind}-{}",env.loader_version),"primary":true}]},"files":files,"overrides":"overrides"}),
    )
}
