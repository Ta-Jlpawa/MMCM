use super::*;
use serde_json::json;
pub fn parse(v: &Value) -> Result<PackDefinition> {
    if v.get("formatVersion").and_then(Value::as_u64) != Some(1)
        || v.get("game").and_then(Value::as_str) != Some("minecraft")
    {
        return Err(error("unsupportedPack", "不支持的 Modrinth 整合包格式"));
    }
    let deps = v
        .get("dependencies")
        .and_then(Value::as_object)
        .ok_or_else(|| error("invalidPack", "缺少环境依赖"))?;
    let mut loader = None;
    let mut mc = None;
    for (key, value) in deps {
        let version = value
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| error("invalidPack", "环境版本必须是非空字符串"))?;
        if key == "minecraft" {
            mc = Some(version);
            continue;
        }
        let kind = match key.as_str() {
            "fabric-loader" => LoaderKind::Fabric,
            "forge" => LoaderKind::Forge,
            "neoforge" => LoaderKind::NeoForge,
            _ => {
                return Err(error(
                    "unsupportedEnvironment",
                    format!("不支持的必需环境：{key}"),
                ));
            }
        };
        if loader.replace((kind, version)).is_some() {
            return Err(error("unsupportedEnvironment", "包声明了多个互斥加载器"));
        }
    }
    let (loader, version) = loader.ok_or_else(|| {
        error(
            "unsupportedEnvironment",
            "首版不支持未声明加载器的原版整合包",
        )
    })?;
    let environment = environment(
        mc.ok_or_else(|| error("invalidPack", "缺少 Minecraft 版本"))?,
        loader,
        version,
    )?;
    let mut files = vec![];
    let mut seen = BTreeSet::new();
    for (index, f) in array(v, "files")?.iter().enumerate() {
        let path = content_path(string(f, "path")?)?;
        if !seen.insert(path.to_lowercase()) {
            return Err(error("packCollision", "下载清单包含重复路径"));
        }
        let mut optional = false;
        let mut unsupported = false;
        if let Some(env) = f.get("env") {
            let env = env
                .as_object()
                .ok_or_else(|| error("invalidPack", "文件环境标记格式无效"))?;
            for side in ["client", "server"] {
                match env.get(side).and_then(Value::as_str) {
                    Some("required") => {}
                    Some("optional") => {
                        if side == "client" {
                            optional = true
                        }
                    }
                    Some("unsupported") => {
                        if side == "client" {
                            unsupported = true
                        }
                    }
                    _ => return Err(error("invalidPack", "文件环境标记无效")),
                }
            }
        }
        let hashes = f
            .get("hashes")
            .ok_or_else(|| error("invalidPack", "文件缺少摘要"))?;
        let sha1 = string(hashes, "sha1")?;
        let sha512 = string(hashes, "sha512")?;
        if !valid_hash(sha1, 40) || !valid_hash(sha512, 128) {
            return Err(error("integrity", "文件摘要格式无效"));
        }
        let size = f
            .get("fileSize")
            .and_then(Value::as_u64)
            .filter(|n| *n <= MAX_FILE)
            .ok_or_else(|| error("packBudget", "文件大小无效或超出预算"))?;
        let urls = array(f, "downloads")?
            .iter()
            .map(|u| {
                u.as_str()
                    .ok_or_else(|| error("invalidPack", "下载地址必须是字符串"))
                    .and_then(|u| {
                        let url = reqwest::Url::parse(u)
                            .map_err(|_| error("invalidPack", "下载地址无效"))?;
                        if url.scheme() != "https"
                            || !url.username().is_empty()
                            || url.password().is_some()
                            || u.chars().any(char::is_whitespace)
                        {
                            return Err(error("packUrl", "下载地址必须是不含凭据的 HTTPS URL"));
                        }
                        Ok(u.into())
                    })
            })
            .collect::<Result<Vec<String>>>()?;
        if urls.is_empty() || urls.len() > 16 {
            return Err(error("invalidPack", "下载位置数量无效"));
        }
        if unsupported {
            continue;
        }
        let is_mod = path.starts_with("mods/") && path.ends_with(".jar");
        files.push(PackFile {
            id: format!("download:{index}"),
            path,
            source: PackFileSource::Public {
                urls,
                hashes: PackHashes {
                    sha1: Some(sha1.to_lowercase()),
                    sha512: Some(sha512.to_lowercase()),
                    sha256: None,
                },
            },
            size: Some(size),
            required: !optional,
            is_mod,
            layer: 0,
        });
    }
    Ok(PackDefinition {
        format: PackFormat::Modrinth,
        metadata: metadata(v, PackFormat::Modrinth)?,
        environment,
        archive_sha256: String::new(),
        files,
        warnings: vec![],
    })
}
pub fn write(p: &PackDefinition) -> Result<Value> {
    let env = &p.environment;
    environment(&env.minecraft, env.loader, &env.loader_version)?;
    let key = match env.loader {
        LoaderKind::Fabric => "fabric-loader",
        LoaderKind::Forge => "forge",
        LoaderKind::NeoForge => "neoforge",
        _ => return Err(error("unsupportedEnvironment", "不支持的加载器")),
    };
    let mut deps = json!({"minecraft":env.minecraft});
    deps[key] = json!(env.loader_version);
    let mut files = vec![];
    for f in &p.files {
        content_path(&f.path)?;
        match &f.source {
            PackFileSource::Public { urls, hashes } => {
                if !hashes.sha1.as_ref().is_some_and(|s| valid_hash(s, 40))
                    || !hashes.sha512.as_ref().is_some_and(|s| valid_hash(s, 128))
                {
                    return Err(error("integrity", "mrpack 引用必须包含完整摘要"));
                }
                files.push(json!({"path":f.path,"hashes":{"sha1":hashes.sha1,"sha512":hashes.sha512},"downloads":urls,"fileSize":f.size.ok_or_else(||error("invalidPack","引用缺少大小"))?,"env":{"client":if f.required{"required"}else{"optional"},"server":"unsupported"}}));
            }
            PackFileSource::Embedded { .. } => {}
            _ => return Err(error("packReference", "不能将私有平台引用直接写入 mrpack")),
        }
    }
    Ok(
        json!({"formatVersion":1,"game":"minecraft","versionId":p.metadata.version,"name":p.metadata.name,"summary":p.metadata.summary,"dependencies":deps,"files":files}),
    )
}
