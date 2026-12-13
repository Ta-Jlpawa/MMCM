use crate::storage::file_errors::InstanceError;
use crate::{
    adapters::{config, mod_metadata},
    domain::*,
    storage::{GameDirectory, game_paths, platform},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

pub(crate) struct ScanOutput {
    pub report: ScanReport,
    pub mods: Vec<ModArtifact>,
    pub configs: Vec<ConfigSummary>,
}

pub(crate) fn check_cancel(cancel: &AtomicBool) -> Result<(), InstanceError> {
    if cancel.load(Ordering::Relaxed) {
        Err(InstanceError::Cancelled)
    } else {
        Ok(())
    }
}

pub(crate) fn scan(
    game: &GameDirectory,
    cancel: &AtomicBool,
    progress: impl Fn(&str, u32, u32),
) -> Result<ScanOutput, InstanceError> {
    let _root_guard = platform::directory_guard(game.path())?;
    if platform::identity(&_root_guard)? != game.identity {
        return Err(InstanceError::RootChanged);
    }
    check_cancel(cancel)?;
    progress("environment", 0, 0);
    let environment = detect_environment(game, cancel)?;
    let mut warnings = Vec::new();
    let mut paths = Vec::new();
    collect(
        game,
        Path::new("mods"),
        false,
        0,
        cancel,
        &mut paths,
        &mut warnings,
    )?;
    paths.retain(|(path, _)| path.to_ascii_lowercase().ends_with(".jar"));
    collect(
        game,
        Path::new(".mmcm-disabled"),
        false,
        0,
        cancel,
        &mut paths,
        &mut warnings,
    )?;
    paths.retain(|(path, _)| path.to_ascii_lowercase().ends_with(".jar"));
    let total = paths.len() as u32;
    let mut mods = Vec::new();
    for (index, (relative_path, size)) in paths.into_iter().enumerate() {
        check_cancel(cancel)?;
        progress("mods", index as u32, total);
        let mut artifact = ModArtifact {
            enabled: relative_path.starts_with("mods/"),
            id: uuid::Uuid::new_v4().to_string(),
            relative_path,
            sha256: None,
            size_bytes: size.to_string(),
            source: "local".into(),
            mods: Vec::new(),
            issues: Vec::new(),
        };
        let read = (|| -> Result<(), InstanceError> {
            if size > 512 * 1024 * 1024 {
                return Err(InstanceError::Limit);
            }
            let resolved = game.resolve(Path::new(&artifact.relative_path))?;
            let mut file = open_read(&resolved.path)?;
            let mut digest = Sha256::new();
            let mut buffer = [0; 65536];
            let mut read_bytes = 0u64;
            loop {
                check_cancel(cancel)?;
                let count = file.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                read_bytes += count as u64;
                if read_bytes > 512 * 1024 * 1024 {
                    return Err(InstanceError::Limit);
                }
                digest.update(&buffer[..count]);
            }
            let hash = format!("{:x}", digest.finalize());
            file.seek(SeekFrom::Start(0))?;
            (artifact.mods, artifact.issues) = mod_metadata::read(file, &hash, cancel);
            artifact.sha256 = Some(hash);
            Ok(())
        })();
        if matches!(read, Err(InstanceError::Cancelled)) {
            return Err(InstanceError::Cancelled);
        }
        if let Err(error) = read {
            artifact.issues.push(error.code().into());
        }
        mods.push(artifact);
    }
    progress("mods", total, total);
    let mut identities: HashMap<String, usize> = HashMap::new();
    for artifact in &mods {
        if !artifact.enabled {
            continue;
        }
        for declaration in &artifact.mods {
            *identities
                .entry(format!("{:?}:{}", declaration.loader, declaration.id))
                .or_default() += 1;
        }
    }
    for artifact in &mut mods {
        if !artifact.enabled {
            continue;
        }
        if artifact.mods.iter().any(|m| {
            identities
                .get(&format!("{:?}:{}", m.loader, m.id))
                .copied()
                .unwrap_or(0)
                > 1
        }) {
            artifact.issues.push("DUPLICATE_MOD_ID".into());
        }
    }
    check_cancel(cancel)?;
    progress("configs", 0, 0);
    let mut configs = Vec::new();
    for (directory, scope) in [
        ("config", ConfigScope::Instance),
        ("defaultconfigs", ConfigScope::DefaultTemplate),
    ] {
        let mut paths = Vec::new();
        collect(
            game,
            Path::new(directory),
            true,
            0,
            cancel,
            &mut paths,
            &mut warnings,
        )?;
        for (relative_path, size) in paths {
            check_cancel(cancel)?;
            configs.push(ConfigSummary {
                id: uuid::Uuid::new_v4().to_string(),
                format: config_format(&relative_path),
                relative_path,
                scope,
                size_bytes: size.to_string(),
                issues: if size > config::MAX_CONFIG_BYTES as u64 {
                    vec!["CONFIG_RESOURCE_LIMIT".into()]
                } else {
                    Vec::new()
                },
            });
        }
    }
    if game
        .path()
        .join("config/fabric_loader_dependencies.json")
        .is_file()
    {
        warnings.push("FABRIC_DEPENDENCY_OVERRIDES_UNVERIFIED".into());
    }
    let warning_count = mods
        .iter()
        .filter(|artifact| !artifact.issues.is_empty())
        .count()
        + configs
            .iter()
            .filter(|config| !config.issues.is_empty())
            .count();
    if warning_count > 0 {
        warnings.push(format!("FILES_WITH_WARNINGS:{warning_count}"));
    }
    progress("configs", configs.len() as u32, configs.len() as u32);
    Ok(ScanOutput {
        report: ScanReport {
            detected_environment: environment,
            artifact_count: mods.len() as u32,
            declaration_count: mods.iter().map(|m| m.mods.len() as u32).sum(),
            config_count: configs.len() as u32,
            warnings,
        },
        mods,
        configs,
    })
}

pub(crate) fn open_read(path: &Path) -> Result<File, InstanceError> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1).custom_flags(0x00200000);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() || !platform::regular_file(&file)? {
        return Err(InstanceError::UnsafePath);
    }
    Ok(file)
}

pub(crate) fn config_format(path: &str) -> ConfigFormat {
    match Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("toml") => ConfigFormat::Toml,
        Some("json") => ConfigFormat::Json,
        _ => ConfigFormat::Text,
    }
}

// 授权范围固定为这三个目录；不跟随重解析点，也不进入存档与账号目录。
#[allow(clippy::too_many_arguments)]
fn collect(
    game: &GameDirectory,
    relative: &Path,
    recursive: bool,
    depth: usize,
    cancel: &AtomicBool,
    files: &mut Vec<(String, u64)>,
    warnings: &mut Vec<String>,
) -> Result<(), InstanceError> {
    check_cancel(cancel)?;
    if depth > 16 || files.len() >= 10000 {
        return Err(InstanceError::Limit);
    }
    let path = game.path().join(relative);
    let guard = match platform::directory_guard(&path) {
        Ok(guard) => guard,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => {
            push_warning(warnings, "DIRECTORY_SKIPPED", relative);
            return Ok(());
        }
    };
    let entries = match fs::read_dir(&path) {
        Ok(entries) => entries,
        Err(_) => {
            push_warning(warnings, "DIRECTORY_UNREADABLE", relative);
            return Ok(());
        }
    };
    let mut count = 0;
    for entry in entries {
        count += 1;
        check_cancel(cancel)?;
        if count > 10000 || files.len() >= 10000 {
            return Err(InstanceError::Limit);
        }
        let Ok(entry) = entry else {
            push_warning(warnings, "ENTRY_UNREADABLE", relative);
            continue;
        };
        let child = relative.join(entry.file_name());
        if game_paths::validate_relative(&child).is_err() {
            push_warning(warnings, "PATH_SKIPPED", &child);
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(entry.path()) else {
            push_warning(warnings, "ENTRY_UNREADABLE", &child);
            continue;
        };
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                push_warning(warnings, "LINK_SKIPPED", &child);
                continue;
            }
        }
        if metadata.file_type().is_symlink() {
            push_warning(warnings, "LINK_SKIPPED", &child);
            continue;
        }
        if metadata.is_dir() && recursive {
            collect(game, &child, recursive, depth + 1, cancel, files, warnings)?;
        } else if metadata.is_file() {
            files.push((child.to_string_lossy().replace('\\', "/"), metadata.len()));
        }
    }
    drop(guard);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(())
}

fn push_warning(warnings: &mut Vec<String>, code: &str, relative: &Path) {
    if warnings.len() < 100 {
        warnings.push(format!(
            "{code}:{}",
            relative.to_string_lossy().replace('\\', "/")
        ));
    }
}

pub(crate) fn detect_environment(
    game: &GameDirectory,
    cancel: &AtomicBool,
) -> Result<InstanceEnvironment, InstanceError> {
    let _guard = platform::directory_guard(game.path())?;
    if platform::identity(&_guard)? != game.identity {
        return Err(InstanceError::RootChanged);
    }
    let mut candidates = Vec::new();
    let preferred = game
        .path()
        .file_name()
        .map(|name| format!("{}.json", name.to_string_lossy()));
    let mut entries = if let Some(name) = preferred.filter(|name| game.path().join(name).is_file())
    {
        // 优先实例同名声明，避免备份版本和配置 JSON 干扰环境判断。
        let mut names = vec![std::ffi::OsString::from(name)];
        if game.path().join("mmc-pack.json").is_file() {
            names.push("mmc-pack.json".into());
        }
        names
    } else {
        fs::read_dir(game.path())?
            .filter_map(Result::ok)
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|v| v.eq_ignore_ascii_case("json"))
            })
            .map(|e| e.file_name())
            .take(65)
            .collect::<Vec<_>>()
    };
    entries.sort();
    for name in entries.into_iter().take(64) {
        check_cancel(cancel)?;
        let relative = Path::new(&name);
        let value = (|| -> Result<Value, InstanceError> {
            let resolved = game.resolve(relative)?;
            let file = open_read(&resolved.path)?;
            if file.metadata()?.len() > 2 * 1024 * 1024 {
                return Err(InstanceError::Limit);
            }
            let mut bytes = Vec::new();
            file.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
            Ok(serde_json::from_slice(&bytes)?)
        })();
        let Ok(value) = value else {
            continue;
        };
        let mut environment = InstanceEnvironment::default();
        let mut loader_declarations = Vec::new();
        if name == "mmc-pack.json" {
            if let Some(components) = value.get("components").and_then(Value::as_array) {
                for component in components {
                    let version = component
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    match component.get("uid").and_then(Value::as_str) {
                        Some("net.minecraft") => environment.minecraft_version = version,
                        Some("net.fabricmc.fabric-loader") => {
                            environment.loader = LoaderKind::Fabric;
                            environment.loader_version = version;
                            loader_declarations
                                .push((environment.loader, environment.loader_version.clone()));
                        }
                        Some("net.neoforged") => {
                            environment.loader = LoaderKind::NeoForge;
                            environment.loader_version = version;
                            loader_declarations
                                .push((environment.loader, environment.loader_version.clone()));
                        }
                        Some("net.minecraftforge") => {
                            environment.loader = LoaderKind::Forge;
                            environment.loader_version = version;
                            loader_declarations
                                .push((environment.loader, environment.loader_version.clone()));
                        }
                        _ => (),
                    }
                }
                if environment.minecraft_version.is_some()
                    && environment.loader == LoaderKind::Unknown
                    && components.iter().all(|c| {
                        matches!(
                            c.get("uid").and_then(Value::as_str),
                            Some("net.minecraft" | "org.lwjgl" | "org.lwjgl3")
                        )
                    })
                {
                    environment.loader = LoaderKind::Vanilla;
                }
            }
        } else if value.get("mainClass").is_some() || value.get("inheritsFrom").is_some() {
            environment = environment_from_version(&value);
        } else {
            continue;
        }
        if loader_declarations
            .first()
            .is_some_and(|first| loader_declarations.iter().any(|other| other != first))
        {
            environment.loader = LoaderKind::Unknown;
            environment.loader_version = None;
            environment.evidence.push("ENVIRONMENT_AMBIGUOUS".into());
        }
        if environment.minecraft_version.is_some()
            || environment.loader != LoaderKind::Unknown
            || !environment.evidence.is_empty()
        {
            environment.evidence.push(format!(
                ui_text!("errors.environmentDeclaration"),
                name = name.to_string_lossy()
            ));
            candidates.push(environment);
        }
    }
    let Some(mut environment) = candidates.first().cloned() else {
        return Ok(InstanceEnvironment::default());
    };
    for other in candidates.iter().skip(1) {
        if (environment.minecraft_version.is_some()
            && other.minecraft_version.is_some()
            && environment.minecraft_version != other.minecraft_version)
            || (environment.loader != LoaderKind::Unknown
                && other.loader != LoaderKind::Unknown
                && environment.loader != other.loader)
            || (environment.loader_version.is_some()
                && other.loader_version.is_some()
                && environment.loader_version != other.loader_version)
            || environment
                .evidence
                .iter()
                .chain(&other.evidence)
                .any(|e| e == "ENVIRONMENT_AMBIGUOUS")
        {
            let evidence = candidates
                .iter()
                .flat_map(|v| v.evidence.clone())
                .chain(["ENVIRONMENT_AMBIGUOUS".into()])
                .collect();
            return Ok(InstanceEnvironment {
                evidence,
                ..Default::default()
            });
        }
        if environment.minecraft_version.is_none() {
            environment.minecraft_version = other.minecraft_version.clone();
        }
        if environment.loader == LoaderKind::Unknown {
            environment.loader = other.loader;
        }
        if environment.loader_version.is_none() {
            environment.loader_version = other.loader_version.clone();
        }
        if environment.side == RuntimeSide::Unknown {
            environment.side = other.side;
        }
        environment.evidence.extend(other.evidence.clone());
    }
    Ok(environment)
}

fn argument(args: &[&str], key: &str) -> Option<String> {
    args.iter()
        .enumerate()
        .find_map(|(index, arg)| {
            if *arg == key {
                args.get(index + 1).map(|v| (*v).into())
            } else {
                arg.strip_prefix(&format!("{key}=")).map(str::to_owned)
            }
        })
        .filter(|value: &String| !value.trim().is_empty() && !value.starts_with("--"))
}

pub(crate) fn environment_from_version(value: &serde_json::Value) -> InstanceEnvironment {
    let mut environment = InstanceEnvironment::default();
    let mut declarations = Vec::new();
    let string = |key| value.get(key).and_then(serde_json::Value::as_str);
    if let Some(main) = string("mainClass") {
        if main.contains(".client.") || main.ends_with("Client") {
            environment.side = RuntimeSide::Client;
        } else if main.contains(".server.") || main.ends_with("Server") {
            environment.side = RuntimeSide::Server;
        }
    }
    let mut argument_values: Vec<String> = value
        .get("arguments")
        .and_then(|a| a.get("game"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(str::to_owned)
        .collect();
    if let Some(legacy) = string("minecraftArguments") {
        argument_values.extend(split_arguments(legacy));
    }
    let arguments: Vec<_> = argument_values.iter().map(String::as_str).collect();
    if let Some(target) = argument(&arguments, "--launchTarget") {
        if target.ends_with("client") {
            environment.side = RuntimeSide::Client;
        } else if target.ends_with("server") {
            environment.side = RuntimeSide::Server;
        }
    }
    environment.minecraft_version = argument(&arguments, "--fml.mcVersion");
    if environment.minecraft_version.is_none() {
        environment.minecraft_version = string("inheritsFrom")
            .filter(|s| s.contains('.') && s.chars().all(|c| c.is_ascii_digit() || c == '.'))
            .map(str::to_owned);
    }
    if environment.minecraft_version.is_none()
        && string("mainClass").is_some_and(|s| s.starts_with("net.minecraft."))
        && string("inheritsFrom").is_none()
    {
        environment.minecraft_version = string("id").map(str::to_owned);
    }
    for library in value
        .get("libraries")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(name) = library.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        for (prefix, loader) in [
            ("net.fabricmc:fabric-loader:", LoaderKind::Fabric),
            ("net.minecraftforge:forge:", LoaderKind::Forge),
            ("net.neoforged:forge:", LoaderKind::NeoForge),
            ("net.neoforged:neoforge:", LoaderKind::NeoForge),
        ] {
            if let Some(version) = name.strip_prefix(prefix) {
                environment.loader = loader;
                let version = version.split(':').next().unwrap_or(version);
                if loader == LoaderKind::Forge || prefix == "net.neoforged:forge:" {
                    if let Some((mc, forge)) = version.split_once('-') {
                        environment.minecraft_version = Some(mc.into());
                        environment.loader_version = Some(forge.into());
                    } else {
                        environment.loader_version = Some(version.into());
                    }
                } else {
                    environment.loader_version = Some(version.into());
                }
                declarations.push((environment.loader, environment.loader_version.clone()));
            }
        }
        // FML 的版本不等于 NeoForge 发行版本，只用于确认加载器种类。
        if name.starts_with("net.neoforged.fancymodloader:loader:") {
            declarations.push((LoaderKind::NeoForge, None));
        }
    }
    if let Some(version) = argument(&arguments, "--fml.neoForgeVersion") {
        declarations.push((LoaderKind::NeoForge, Some(version)));
    }
    if let Some(version) = argument(&arguments, "--fml.forgeVersion") {
        let loader = if argument(&arguments, "--fml.forgeGroup").as_deref() == Some("net.neoforged")
        {
            LoaderKind::NeoForge
        } else {
            LoaderKind::Forge
        };
        declarations.push((loader, Some(version)));
    }
    if string("mainClass").is_some_and(|main| {
        matches!(
            main,
            "net.fabricmc.loader.launch.knot.KnotClient"
                | "net.fabricmc.loader.impl.launch.knot.KnotClient"
                | "net.fabricmc.loader.launch.knot.KnotServer"
                | "net.fabricmc.loader.impl.launch.knot.KnotServer"
                | "net.fabricmc.loader.launch.server.FabricServerLauncher"
                | "net.fabricmc.loader.impl.launch.server.FabricServerLauncher"
        )
    }) {
        declarations.push((LoaderKind::Fabric, None));
    }
    for (index, token) in arguments.iter().enumerate() {
        let tweak = if *token == "--tweakClass" {
            arguments.get(index + 1).copied()
        } else {
            token.strip_prefix("--tweakClass=")
        };
        match tweak {
            Some(
                "net.minecraftforge.fml.common.launcher.FMLTweaker"
                | "cpw.mods.fml.common.launcher.FMLTweaker",
            ) => declarations.push((LoaderKind::Forge, None)),
            Some(
                "net.fabricmc.loader.launch.FabricClientTweaker"
                | "net.fabricmc.loader.launch.FabricServerTweaker",
            ) => declarations.push((LoaderKind::Fabric, None)),
            _ => (),
        }
    }
    // 互补证据合并，只有具体类型或具体版本互相矛盾才降为未知。
    environment.loader = LoaderKind::Unknown;
    environment.loader_version = None;
    for (loader, version) in &declarations {
        if (environment.loader != LoaderKind::Unknown && environment.loader != *loader)
            || (environment.loader_version.is_some()
                && version.is_some()
                && environment.loader_version != *version)
        {
            environment.loader = LoaderKind::Unknown;
            environment.loader_version = None;
            environment.evidence.push("ENVIRONMENT_AMBIGUOUS".into());
            break;
        }
        environment.loader = *loader;
        if version.is_some() {
            environment.loader_version = version.clone();
        }
    }
    if declarations.is_empty()
        && string("mainClass").is_some_and(|main| {
            matches!(
                main,
                "net.minecraft.client.main.Main" | "net.minecraft.server.Main"
            )
        })
        && string("inheritsFrom").is_none()
    {
        // LaunchWrapper 可能由旧加载器使用，仅将明确的原版入口归类为原版。
        environment.loader = LoaderKind::Vanilla;
    }
    environment
        .evidence
        .push(ui_text!("errors.versionJSONInGameFolder").into());
    environment
}

fn split_arguments(text: &str) -> Vec<String> {
    // 旧启动声明的引号仅用于组合参数，不执行命令或展开变量。
    let mut args = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    for c in text.chars() {
        if matches!(c, '\'' | '"') && (quote.is_none() || quote == Some(c)) {
            quote = if quote.is_some() { None } else { Some(c) };
        } else if c.is_whitespace() && quote.is_none() {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        args.push(current);
    }
    args
}
