//! 官方环境描述、固定资源闭包与隔离安装；不发布文件或修改登记目录。
use super::{
    files,
    http::{DownloadKind, DownloadSpec, PackHttp},
    parallel,
    process::{self, ProcessRequest},
    recovery::{Part, Recovery},
    repair::{self, RepairOffers, Replacement},
    session::Job,
};
use crate::{
    adapters::modpack::{self, MAX_ENTRIES, MAX_EXPANDED, MAX_MANIFEST, Result, error},
    domain::{EnvironmentSpec, LoaderKind, PackHashes, PackImportSettings},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
    time::Duration,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentResource {
    pub path: String,
    pub url: String,
    pub hashes: PackHashes,
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone)]
pub struct EnvironmentDescription {
    pub spec: EnvironmentSpec,
    pub java_major: u32,
    pub minecraft: Value,
    pub minecraft_bytes: Vec<u8>,
    pub resources: Vec<EnvironmentResource>,
}

/// 已校验的暂存内容；提交方只发布这些文件，不递归发布安装器工作目录。
#[derive(Debug, Clone)]
pub struct InstalledEnvironment {
    pub instance_profile: Option<Value>,
    pub asset_index_override: Option<Value>,
    pub shared: Vec<(String, PackHashes, u64)>,
    pub java: Option<PathBuf>,
    pub complete: bool,
    pub warnings: Vec<String>,
    pub installer_sha256: Option<String>,
}

#[derive(Clone)]
pub struct EnvironmentInstaller {
    pub http: PackHttp,
    /// NT 版本由宿主提供，测试可提供固定值；规则不得使用包内声明替代宿主信息。
    pub windows_version: String,
}

pub struct InstallTarget<'a> {
    pub stage: &'a Path,
    pub shared_root: &'a Path,
    pub directory_id: &'a str,
}

pub struct InstallPolicy<'a> {
    pub spec: &'a EnvironmentSpec,
    pub settings: PackImportSettings,
    pub java: Option<&'a Path>,
}

type EnvironmentProgress<'a> = dyn FnMut(&str, u64, u64) + Send + 'a;

#[derive(Clone, Copy)]
pub(super) struct InstallHooks<'a> {
    pub repairs: &'a RepairOffers,
    pub recovery: &'a Recovery,
    pub job: &'a Job,
}

struct EnvironmentWork<'a, 'callback> {
    workers: usize,
    cancel: &'a AtomicBool,
    progress: Mutex<&'a mut EnvironmentProgress<'callback>>,
    hooks: Option<InstallHooks<'a>>,
}

impl EnvironmentWork<'_, '_> {
    fn report(&self, path: &str, done: u64, total: u64) {
        (self.progress.lock().unwrap())(path, done, total);
    }
    fn stage(&self, part: Part) {
        if let Some(hooks) = self.hooks {
            hooks.recovery.stage(part);
        }
    }
    fn skips(&self, part: &Part) -> bool {
        self.hooks.is_some_and(|hooks| hooks.recovery.skips(part))
    }
    fn skips_file(&self, path: &str) -> bool {
        self.hooks
            .is_some_and(|hooks| hooks.recovery.skips_file(path))
    }
    fn file_result<T>(&self, path: &str, result: Result<T>) -> Result<T> {
        match self.hooks {
            Some(hooks) => result.map_err(|e| hooks.recovery.file_error(path, e)),
            None => result,
        }
    }
    fn plan(&self, items: &[EnvironmentResource], shared: &Path, http: &PackHttp) {
        if let Some(hooks) = self.hooks {
            hooks.job.plan_downloads(
                items
                    .iter()
                    .filter(|item| {
                        !self.skips_file(&item.path)
                            && !shared.join(&item.path).is_file()
                            && !http
                                .recent()
                                .is_some_and(|cache| cache.has_candidate(&item.hashes))
                    })
                    .map(|item| (item.path.as_str(), item.bytes)),
            );
        }
    }
    fn reused(&self, path: &str) {
        if let Some(hooks) = self.hooks {
            hooks.job.download_reused(path);
        }
    }
}

pub(super) fn is_asset_index(path: &str) -> bool {
    path.strip_prefix("assets/indexes/")
        .is_some_and(|name| !name.contains('/') && name.ends_with(".json"))
}

fn asset_index_objects(path: &Path) -> Result<BTreeMap<String, (String, u64)>> {
    let index = read_json(path)?;
    for field in ["virtual", "map_to_resources"] {
        if index
            .get(field)
            .is_some_and(|value| value.as_bool() != Some(false))
        {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.legacyMappedAssetsUnsupported"),
            ));
        }
    }
    let objects = index["objects"]
        .as_object()
        .ok_or_else(|| error("invalidMetadata", ui_text!("errors.assetIndexLacksObjects")))?;
    if objects.len() > MAX_ENTRIES {
        return Err(error("packBudget", ui_text!("errors.tooManyAssetEntries")));
    }
    objects
        .iter()
        .map(|(name, entry)| {
            let hash = text(entry, "hash")?;
            if !modpack::valid_hash(hash, 40) {
                return Err(error(
                    "invalidMetadata",
                    ui_text!("errors.invalidAssetSHA1"),
                ));
            }
            Ok((name.clone(), (hash.to_ascii_lowercase(), size(entry)?)))
        })
        .collect()
}

pub(super) fn compatible_asset_index(local: &Path, expected: &Path) -> bool {
    asset_index_objects(local).is_ok_and(|local| index_covers(&local, expected))
}

fn index_covers(local: &BTreeMap<String, (String, u64)>, expected: &Path) -> bool {
    asset_index_objects(expected).is_ok_and(|expected| {
        expected
            .iter()
            .all(|(name, file)| local.get(name) == Some(file))
    })
}

pub(super) fn loader_profile_id(spec: &EnvironmentSpec) -> Result<String> {
    let id = match spec.loader {
        LoaderKind::Fabric => format!("fabric-loader-{}-{}", spec.loader_version, spec.minecraft),
        LoaderKind::Forge => format!("{}-forge-{}", spec.minecraft, spec.loader_version),
        LoaderKind::NeoForge => format!("neoforge-{}", spec.loader_version),
        _ => {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.unsupportedModpackLoader"),
            ));
        }
    };
    component(&id)?;
    Ok(id)
}

impl EnvironmentInstaller {
    pub fn describe(
        &self,
        spec: &EnvironmentSpec,
        cancel: &AtomicBool,
    ) -> Result<EnvironmentDescription> {
        modpack::environment(&spec.minecraft, spec.loader, &spec.loader_version)?;
        let manifest = self.http.json(
            "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json",
            DownloadKind::Environment,
            cancel,
        )?;
        let versions = manifest["versions"].as_array().ok_or_else(|| {
            error(
                "invalidMetadata",
                ui_text!("errors.invalidOfficialVersionList"),
            )
        })?;
        let entry = versions
            .iter()
            .find(|v| v["id"].as_str() == Some(&spec.minecraft))
            .ok_or_else(|| {
                error(
                    "unsupportedEnvironment",
                    ui_text!("errors.exactMinecraftVersionNotInOfficialList"),
                )
            })?;
        let bytes = self.http.bytes(
            text(entry, "url")?,
            DownloadKind::Environment,
            MAX_MANIFEST,
            cancel,
        )?;
        let expected = sha1(entry)?;
        let (actual, _) = files::digest(&mut bytes.as_slice(), cancel, &mut |_, _| {})?;
        if !files::matches(&actual, &expected) {
            return Err(error(
                "integrity",
                ui_text!("errors.minecraftVersionMetadataDigestMismatch"),
            ));
        }
        let minecraft: Value = serde_json::from_slice(&bytes).map_err(|_| {
            error(
                "invalidMetadata",
                ui_text!("errors.minecraftVersionMetadataIsNotJSON"),
            )
        })?;
        let java_major = validate_base(&minecraft, &spec.minecraft)?;
        let mut resources = libraries(&minecraft, &self.windows_version)?;
        resources.push(resource(
            &minecraft["downloads"]["client"],
            format!("versions/{0}/{0}.jar", spec.minecraft),
        )?);
        let index = &minecraft["assetIndex"];
        let index_id = component(text(index, "id")?)?;
        resources.push(resource(index, format!("assets/indexes/{index_id}.json"))?);
        if let Some(logging) = minecraft["logging"]["client"].get("file") {
            resources.push(resource(
                logging,
                format!("assets/log_configs/{}", component(text(logging, "id")?)?),
            )?);
        }
        validate_resources(&resources)?;
        Ok(EnvironmentDescription {
            spec: spec.clone(),
            java_major,
            minecraft,
            minecraft_bytes: bytes,
            resources,
        })
    }

    /// 只在调用方拥有的暂存根安装。共享根仅用于校验后复制，不修改共享根。
    pub fn install(
        &self,
        description: &EnvironmentDescription,
        java: &Path,
        target: InstallTarget<'_>,
        cancel: &AtomicBool,
        progress: &mut EnvironmentProgress<'_>,
    ) -> Result<InstalledEnvironment> {
        self.install_configured(
            Some(description),
            InstallPolicy {
                spec: &description.spec,
                settings: PackImportSettings::default(),
                java: Some(java),
            },
            target,
            cancel,
            progress,
        )
    }

    pub fn install_configured(
        &self,
        description: Option<&EnvironmentDescription>,
        policy: InstallPolicy<'_>,
        target: InstallTarget<'_>,
        cancel: &AtomicBool,
        progress: &mut EnvironmentProgress<'_>,
    ) -> Result<InstalledEnvironment> {
        self.install_with_repairs(description, policy, target, cancel, progress, None)
    }

    pub(super) fn install_with_repairs(
        &self,
        description: Option<&EnvironmentDescription>,
        policy: InstallPolicy<'_>,
        target: InstallTarget<'_>,
        cancel: &AtomicBool,
        progress: &mut EnvironmentProgress<'_>,
        hooks: Option<InstallHooks<'_>>,
    ) -> Result<InstalledEnvironment> {
        let InstallPolicy {
            spec,
            settings,
            java,
        } = policy;
        let work = EnvironmentWork {
            workers: settings.workers(),
            cancel,
            progress: Mutex::new(progress),
            hooks,
        };
        let InstallTarget {
            stage,
            shared_root,
            directory_id,
        } = target;
        let directory_id = component(directory_id)?;
        fs::create_dir_all(stage)?;
        let _stage_guard = crate::storage::platform::directory_guard(stage)?;
        let game = stage.join("game");
        if !game.exists() {
            fs::create_dir(&game)?;
        }
        let _game_guard = crate::storage::platform::directory_guard(&game)?;
        let mc = &spec.minecraft;
        let mut acquired = BTreeMap::new();
        let mut asset_index_override = None;
        let mut base_complete = false;
        work.stage(Part::Base);
        let mut installer_ready = false;
        if let Some(description) = description.filter(|_| !work.skips(&Part::Base)) {
            base_complete = true;
            installer_ready = true;
            if settings.auto_install_minecraft
                || shared_root
                    .join(format!("versions/{mc}/{mc}.json"))
                    .try_exists()?
            {
                write_exact(
                    &game,
                    &format!("versions/{mc}/{mc}.json"),
                    &description.minecraft_bytes,
                    cancel,
                )?;
            } else {
                base_complete = false;
                installer_ready = false;
            }
            let base = self.acquire_many(
                &description.resources,
                &game,
                shared_root,
                &work,
                settings.auto_install_minecraft,
            )?;
            for (resource, ready) in description.resources.iter().zip(base) {
                if !ready {
                    base_complete = false;
                    if !resource.path.starts_with("assets/") {
                        installer_ready = false;
                    }
                    continue;
                }
                acquired.insert(resource.path.clone(), resource.clone());
            }

            let index_path = format!(
                "assets/indexes/{}.json",
                component(text(&description.minecraft["assetIndex"], "id")?)?
            );
            if acquired.contains_key(&index_path) {
                let index = files::child(&game, &index_path)?;
                let objects = work.file_result(&index_path, asset_index_objects(&index))?;
                // 相同编号可对应不同资源表。保留共享索引，把已校验的目标表按摘要另存并绑定本实例。
                let local = files::child(shared_root, &index_path)?;
                if local.try_exists()? {
                    let _guards = existing_parents(shared_root, &index_path)?;
                    if let Ok(existing) = asset_index_objects(&local)
                        && !objects
                            .iter()
                            .all(|(key, value)| existing.get(key) == Some(value))
                    {
                        let mut item = acquired.remove(&index_path).expect("已获取索引");
                        let mut descriptor = description.minecraft["assetIndex"].clone();
                        let id =
                            format!("mmcm-{}", text(&descriptor, "sha1")?.to_ascii_lowercase());
                        item.path = format!("assets/indexes/{id}.json");
                        let destination = files::child(&game, &item.path)?;
                        if destination != index {
                            if destination.try_exists()? {
                                files::verify(&destination, &item.hashes, item.bytes, cancel)?;
                            } else {
                                files::copy(
                                    &index,
                                    &destination,
                                    &item.hashes,
                                    cancel,
                                    &mut |_, _| {},
                                )?;
                            }
                        }
                        acquired.insert(item.path.clone(), item);
                        descriptor["id"] = json!(id);
                        asset_index_override = Some(descriptor);
                    }
                }
                let mut assets = BTreeMap::new();
                for (hash, bytes) in objects.into_values() {
                    let path = format!("assets/objects/{}/{}", &hash[..2], hash);
                    if let Some(previous) = assets.insert(
                        path.clone(),
                        EnvironmentResource {
                            path,
                            url: format!(
                                "https://resources.download.minecraft.net/{}/{}",
                                &hash[..2],
                                hash
                            ),
                            hashes: PackHashes {
                                sha1: Some(hash),
                                ..Default::default()
                            },
                            bytes: Some(bytes),
                        },
                    ) && previous.bytes != Some(bytes)
                    {
                        return Err(error(
                            "invalidMetadata",
                            ui_text!("errors.conflictingSizesForTheSameAssetDigest"),
                        ));
                    }
                }
                let assets: Vec<_> = assets.into_values().collect();
                validate_resources(
                    &description
                        .resources
                        .iter()
                        .chain(&assets)
                        .cloned()
                        .collect::<Vec<_>>(),
                )?;
                let ready = self.acquire_many(
                    &assets,
                    &game,
                    shared_root,
                    &work,
                    settings.auto_install_minecraft,
                )?;
                for (item, ready) in assets.into_iter().zip(ready) {
                    if !ready {
                        base_complete = false;
                        continue;
                    }
                    acquired.insert(item.path.clone(), item);
                }
            }
        }
        let mut warnings = Vec::new();
        if !base_complete {
            warnings.push(format!(
                ui_text!("errors.installMissingMinecraftComponentsManually"),
                version = spec.minecraft
            ));
        }
        let needs_installer = matches!(spec.loader, LoaderKind::Forge | LoaderKind::NeoForge);
        work.stage(Part::Loader);
        let install_loader = settings.auto_install_loader
            && !work.skips(&Part::Loader)
            && (!needs_installer || (installer_ready && java.is_some()));
        let mut profile = None;
        let mut installer_sha256 = None;
        if install_loader {
            let (mut loader_profile, installer_hash) = match spec.loader {
                LoaderKind::Fabric => (self.fabric(spec, cancel)?, None),
                LoaderKind::Forge | LoaderKind::NeoForge => self.forge(
                    description.expect("已确认本体"),
                    java.expect("已确认 Java"),
                    stage,
                    &game,
                    shared_root,
                    &work,
                )?,
                _ => {
                    return Err(error(
                        "unsupportedEnvironment",
                        ui_text!("errors.unsupportedLoader"),
                    ));
                }
            };
            installer_sha256 = installer_hash;
            validate_loader_profile(&loader_profile, spec)?;
            let loader_items = libraries(&loader_profile, &self.windows_version)?;
            work.plan(&loader_items, shared_root, &self.http);
            let mut loader_complete = true;
            let loader_items = parallel::map(&loader_items, work.workers, cancel, |item| {
                if work.skips_file(&item.path) {
                    return Ok(None);
                }
                let prepared = (|| {
                    let mut item = item.clone();
                    // 安装器生成的客户端派生库没有远端摘要，必须已经由受信安装器生成。
                    let path = files::child(&game, &item.path)?;
                    if item.hashes.sha1.is_none()
                        && item.hashes.sha256.is_none()
                        && item.hashes.sha512.is_none()
                    {
                        if path.exists() && installer_sha256.is_some() {
                            let (hashes, bytes) = files::hashes(&path, cancel)?;
                            item.hashes = hashes;
                            item.bytes = Some(bytes);
                        } else {
                            item.hashes = self.maven_checksum(&item.url, cancel)?;
                        }
                    }
                    self.acquire(&item, &game, shared_root, &work)?;
                    Ok(Some(item))
                })();
                work.file_result(&item.path, prepared)
            })?;
            for item in loader_items {
                let Some(item) = item else {
                    loader_complete = false;
                    continue;
                };
                if let Some(old) = acquired.insert(item.path.clone(), item.clone())
                    && !files::matches(&item.hashes, &old.hashes)
                {
                    return Err(error(
                        "environmentConflict",
                        ui_text!("errors.loaderAndGameLibraryDeclarationsConflict"),
                    ));
                }
            }
            // 只复核已准备的基础描述，不为关闭的操作生成新的本体入口。
            if let Some(description) = description
                && game.join(format!("versions/{mc}/{mc}.json")).try_exists()?
            {
                write_exact(
                    &game,
                    &format!("versions/{mc}/{mc}.json"),
                    &description.minecraft_bytes,
                    cancel,
                )?;
            }
            loader_profile["id"] = json!(directory_id);
            loader_profile["inheritsFrom"] = json!(mc);
            loader_profile["jar"] = json!(mc);
            profile = Some(loader_profile);
            base_complete &= loader_complete;
        } else {
            warnings.push(format!(
                ui_text!("errors.installManuallyAutomaticSetupIsOffOr"),
                loader = format!("{:?}", spec.loader),
                version = spec.loader_version
            ));
        }
        let mut shared = Vec::new();
        // Forge 的部分客户端派生库不直接列在启动 JSON 中，保留官方安装器生成的完整库集合。
        if installer_sha256.is_some() {
            for (path, hashes, bytes) in files::inventory(&game.join("libraries"), cancel)? {
                let path = format!("libraries/{path}");
                if !acquired.contains_key(&path) && !work.skips_file(&path) {
                    shared.push((path, hashes, bytes));
                }
            }
        }
        for item in acquired.values() {
            let hashes = files::verify(
                &files::child(&game, &item.path)?,
                &item.hashes,
                item.bytes,
                cancel,
            )?;
            shared.push((
                item.path.clone(),
                hashes,
                fs::metadata(files::child(&game, &item.path)?)?.len(),
            ));
        }
        let base_json = format!("versions/{mc}/{mc}.json");
        if files::child(&game, &base_json)?.try_exists()? {
            let (hash, length) = files::hashes(&files::child(&game, &base_json)?, cancel)?;
            shared.push((base_json, hash, length));
        }
        modpack::check_paths(shared.iter().map(|f| f.0.as_str()))?;
        Ok(InstalledEnvironment {
            asset_index_override,
            shared,
            java: java.map(Path::to_owned),
            complete: base_complete && profile.is_some(),
            instance_profile: profile,
            warnings,
            installer_sha256,
        })
    }

    pub fn describe_existing(
        &self,
        spec: &EnvironmentSpec,
        root: &Path,
    ) -> Result<Option<EnvironmentDescription>> {
        let path = files::child(
            root,
            &format!("versions/{0}/{0}.json", component(&spec.minecraft)?),
        )?;
        if !path.try_exists()? {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        files::open(&path)?
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_MANIFEST {
            return Err(error("packBudget", ui_text!("errors.gameMetadataTooLarge")));
        }
        let minecraft: Value = serde_json::from_slice(&bytes)?;
        let java_major = validate_base(&minecraft, &spec.minecraft)?;
        let mut resources = libraries(&minecraft, &self.windows_version)?;
        resources.push(resource(
            &minecraft["downloads"]["client"],
            format!("versions/{0}/{0}.jar", spec.minecraft),
        )?);
        let index = &minecraft["assetIndex"];
        resources.push(resource(
            index,
            format!("assets/indexes/{}.json", component(text(index, "id")?)?),
        )?);
        if let Some(logging) = minecraft["logging"]["client"].get("file") {
            resources.push(resource(
                logging,
                format!("assets/log_configs/{}", component(text(logging, "id")?)?),
            )?);
        }
        validate_resources(&resources)?;
        Ok(Some(EnvironmentDescription {
            spec: spec.clone(),
            java_major,
            minecraft,
            minecraft_bytes: bytes,
            resources,
        }))
    }

    fn reuse(
        &self,
        item: &EnvironmentResource,
        game: &Path,
        shared: &Path,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        let destination = files::child(game, &item.path)?;
        if destination.try_exists()? {
            files::verify(&destination, &item.hashes, item.bytes, cancel)?;
            return Ok(true);
        }
        let source = files::child(shared, &item.path)?;
        if !source.try_exists()? {
            return Ok(false);
        }
        let _source_guards = existing_parents(shared, &item.path)?;
        if let Err(issue) =
            repair::check_shared(&source, &item.path, &item.hashes, item.bytes, cancel, None)
        {
            if issue.code == "sharedResourceConflict"
                && is_asset_index(&item.path)
                && asset_index_objects(&source).is_ok()
            {
                // 本体下载关闭时无需为加载器安装改动资源索引，沿用缺少本体资源的处理。
                return Ok(false);
            }
            return Err(issue);
        }
        let _guards = files::mkdir_parents(game, &item.path)?;
        files::copy(&source, &destination, &item.hashes, cancel, &mut |_, _| {})?;
        Ok(true)
    }

    fn acquire_many(
        &self,
        items: &[EnvironmentResource],
        game: &Path,
        shared: &Path,
        work: &EnvironmentWork<'_, '_>,
        download: bool,
    ) -> Result<Vec<bool>> {
        if download {
            work.plan(items, shared, &self.http);
        }
        parallel::map(items, work.workers, work.cancel, |item| {
            if work.skips_file(&item.path) {
                return Ok(false);
            }
            let result = if download {
                self.acquire(item, game, shared, work).map(|()| true)
            } else {
                self.reuse(item, game, shared, work.cancel)
            };
            work.file_result(&item.path, result)
        })
    }

    fn acquire(
        &self,
        item: &EnvironmentResource,
        game: &Path,
        shared: &Path,
        work: &EnvironmentWork<'_, '_>,
    ) -> Result<()> {
        let cancel = work.cancel;
        files::cancelled(cancel)?;
        if !has_hash(&item.hashes) {
            return Err(error(
                "integrity",
                ui_text!("errors.environmentFileLacksSupportedDigest"),
            ));
        }
        let _guards = files::mkdir_parents(game, &item.path)?;
        let destination = files::child(game, &item.path)?;
        if destination.exists() {
            files::verify(&destination, &item.hashes, item.bytes, cancel)?;
            work.reused(&item.path);
            return Ok(());
        }
        let source = files::child(shared, &item.path)?;
        if source.exists() {
            let _source_guards = existing_parents(shared, &item.path)?;
            let checked = repair::check_shared(
                &source,
                &item.path,
                &item.hashes,
                item.bytes,
                cancel,
                work.hooks.map(|hooks| {
                    (
                        hooks.repairs,
                        Replacement::OfficialDownload(item.url.clone()),
                    )
                }),
            );
            if let Err(issue) = checked {
                if issue.code != "sharedResourceConflict" || !is_asset_index(&item.path) {
                    return Err(issue);
                }
                if asset_index_objects(&source).is_err() {
                    return Err(issue);
                }
                return self.download_resource(item, &destination, work);
            }
            files::copy(&source, &destination, &item.hashes, cancel, &mut |n, t| {
                if work.hooks.is_none() {
                    work.report(&item.path, n, t);
                }
            })?;
            work.reused(&item.path);
        } else {
            if let Some(bytes) = item.bytes {
                check_space(game, bytes)?;
            }
            self.download_resource(item, &destination, work)?;
        }
        Ok(())
    }

    fn download_resource(
        &self,
        item: &EnvironmentResource,
        destination: &Path,
        work: &EnvironmentWork<'_, '_>,
    ) -> Result<()> {
        let spec = DownloadSpec {
            url: &item.url,
            kind: DownloadKind::Environment,
            hashes: &item.hashes,
            size: item.bytes,
        };
        match work.hooks {
            Some(hooks) => self
                .http
                .download_for_import(spec, &item.path, destination, hooks.job),
            None => self
                .http
                .download(spec, destination, work.cancel, &mut |n, t| {
                    work.report(&item.path, n, t)
                }),
        }
    }

    fn fabric(&self, spec: &EnvironmentSpec, cancel: &AtomicBool) -> Result<Value> {
        let url = format!(
            "https://meta.fabricmc.net/v2/versions/loader/{}/{}/profile/json",
            spec.minecraft, spec.loader_version
        );
        let profile = self.http.json(&url, DownloadKind::Environment, cancel)?;
        validate_loader_profile(&profile, spec)?;
        Ok(profile)
    }

    fn maven_checksum(&self, url: &str, cancel: &AtomicBool) -> Result<PackHashes> {
        let bytes = self.http.bytes(
            &format!("{url}.sha1"),
            DownloadKind::Environment,
            1024,
            cancel,
        )?;
        let text = std::str::from_utf8(&bytes)
            .map_err(|_| error("integrity", ui_text!("errors.mavenChecksumIsNotText")))?;
        let hash = text.split_whitespace().next().unwrap_or("");
        if !modpack::valid_hash(hash, 40) {
            return Err(error("integrity", ui_text!("errors.missingValidMavenSHA1")));
        }
        Ok(PackHashes {
            sha1: Some(hash.into()),
            ..Default::default()
        })
    }

    fn forge(
        &self,
        description: &EnvironmentDescription,
        java: &Path,
        stage: &Path,
        game: &Path,
        shared_root: &Path,
        work: &EnvironmentWork<'_, '_>,
    ) -> Result<(Value, Option<String>)> {
        let cancel = work.cancel;
        let spec = &description.spec;
        let url = match spec.loader {
            LoaderKind::Forge => {
                let version = format!("{}-{}", spec.minecraft, spec.loader_version);
                format!(
                    "https://maven.minecraftforge.net/net/minecraftforge/forge/{version}/forge-{version}-installer.jar"
                )
            }
            LoaderKind::NeoForge => format!(
                "https://maven.neoforged.net/releases/net/neoforged/neoforge/{0}/neoforge-{0}-installer.jar",
                spec.loader_version
            ),
            _ => {
                return Err(error(
                    "unsupportedEnvironment",
                    ui_text!("errors.noMatchingOfficialInstaller"),
                ));
            }
        };
        let expected = match self.maven_checksum(&url, cancel) {
            Err(issue)
                if spec.loader == LoaderKind::NeoForge
                    && super::http::source_unavailable(&issue) =>
            {
                // 部分 NeoForge 镜像只同步 JAR 和 Gradle 模块描述，没有独立的 .sha1 文件。
                let base = url.strip_suffix("-installer.jar").expect("固定安装器地址");
                // 模块描述需通过同一镜像地址映射读取，并绑定版本、坐标与文件名。
                let mirror = super::http::bmcl_url(&format!("{base}.module"))
                    .expect("固定 NeoForge Maven 地址");
                let module = self
                    .http
                    .json(mirror.as_str(), DownloadKind::BmclApi, cancel)
                    .map_err(|mut e| {
                        if e.code != "cancelled" {
                            e.message = format!(
                                ui_text!("errors.bmclapiModuleMetadata"),
                                reason = issue.message,
                                details = e.message
                            );
                            e.ui = crate::domain::UiMessage::describe(&e.message);
                        }
                        e
                    })?;
                installer_module_hash(&module, &spec.loader_version)?
            }
            result => result?,
        };
        let installer = stage.join("loader-installer.jar");
        if installer.exists() {
            files::verify(&installer, &expected, None, cancel)?;
            work.reused(ui_text!("errors.loaderInstaller"));
        } else {
            let spec = DownloadSpec {
                url: &url,
                kind: DownloadKind::Environment,
                hashes: &expected,
                size: None,
            };
            match work.hooks {
                Some(hooks) => self.http.download_for_import(
                    spec,
                    ui_text!("errors.loaderInstaller"),
                    &installer,
                    hooks.job,
                )?,
                None => self.http.download(spec, &installer, cancel, &mut |n, t| {
                    work.report(ui_text!("errors.loaderInstaller"), n, t)
                })?,
            }
        }
        let _installer_guard = files::open(&installer)?;
        let (digest, _) = files::hashes(&installer, cancel)?;
        let mut zip = zip::ZipArchive::new(files::open(&installer)?).map_err(|_| {
            error(
                "integrity",
                ui_text!("errors.invalidOfficialInstallerArchive"),
            )
        })?;
        let install = zip_json(&mut zip, "install_profile.json")?;
        validate_installer(&install, spec)?;
        let profile_path = text(&install, "json")?.trim_start_matches('/');
        modpack::relative(profile_path)?;
        let expected_profile = zip_json(&mut zip, profile_path)?;
        validate_loader_profile(&expected_profile, spec)?;
        // 先准备安装器需要的外部依赖，让这些下载也能复用共享文件并走官方源回退。
        let mut dependencies = BTreeMap::new();
        for profile in [&install, &expected_profile] {
            for item in libraries(profile, &self.windows_version)? {
                let path = item.path.strip_prefix("libraries/").expect("运行库前缀");
                if !has_hash(&item.hashes)
                    || item.url.is_empty()
                    || zip.index_for_name(&format!("maven/{path}")).is_some()
                    || super::http::bmcl_url(&item.url).is_none()
                {
                    continue;
                }
                if let Some(previous) = dependencies.insert(item.path.clone(), item.clone())
                    && (previous.bytes != item.bytes || previous.hashes.sha1 != item.hashes.sha1)
                {
                    return Err(error(
                        "environmentConflict",
                        format!(
                            ui_text!("errors.installerLibraryMismatch"),
                            name = item.path
                        ),
                    ));
                }
            }
        }
        drop(zip);
        let dependencies: Vec<_> = dependencies.into_values().collect();
        work.plan(&dependencies, shared_root, &self.http);
        parallel::map(&dependencies, work.workers, cancel, |item| {
            self.acquire(item, game, shared_root, work)
        })?;
        prepare_launcher_profile(game, cancel)?;
        let home = stage.join("installer-home");
        fs::create_dir_all(&home)?;
        let args = vec![
            format!("-Duser.home={}", home.display()),
            "-Djava.awt.headless=true".into(),
            "-jar".into(),
            installer.display().to_string(),
            "--installClient".into(),
            game.display().to_string(),
        ];
        work.report(ui_text!("progress.runningOfficialClientInstaller"), 0, 0);
        process::run(
            ProcessRequest {
                executable: java,
                arguments: &args,
                directory: stage,
                log: &stage.join("installer.log"),
                timeout: Duration::from_secs(1800),
            },
            cancel,
        )?;
        let id = component(text(&install, "version")?)?;
        let profile = read_json(&game.join(format!("versions/{id}/{id}.json")))?;
        verify_generated_outputs(&install, game, cancel)?;
        if profile != expected_profile {
            return Err(error(
                "integrity",
                ui_text!("errors.installedVersionDiffersFromInstallerMetadata"),
            ));
        }
        Ok((profile, digest.sha256))
    }
}

fn installer_module_hash(module: &Value, version: &str) -> Result<PackHashes> {
    let coordinate = &module["component"];
    let name = format!("neoforge-{version}-installer.jar");
    if coordinate["group"] == "net.neoforged"
        && coordinate["module"] == "neoforge"
        && coordinate["version"] == version
    {
        for variant in modpack::array(module, "variants")? {
            for file in variant["files"].as_array().into_iter().flatten() {
                if file["name"] == name && file["url"] == name {
                    return sha1(file);
                }
            }
        }
    }
    Err(error(
        "integrity",
        ui_text!("errors.mirrorMetadataLacksChecksumForThisInstaller"),
    ))
}

// 官方安装器会改写此临时文件，重试时保留其有效结果；它从不发布到用户根目录。
pub fn prepare_launcher_profile(game: &Path, cancel: &AtomicBool) -> Result<()> {
    let path = game.join("launcher_profiles.json");
    if path.try_exists()? {
        let value = read_json(&path)?;
        if !value["profiles"].is_object() {
            return Err(error(
                "integrity",
                ui_text!("errors.invalidStagedLauncherSettings"),
            ));
        }
        return Ok(());
    }
    write_exact(
        game,
        "launcher_profiles.json",
        br#"{"profiles":{},"version":3}"#,
        cancel,
    )
}

pub fn validate_base(v: &Value, id: &str) -> Result<u32> {
    if v["id"].as_str() != Some(id)
        || v.get("inheritsFrom").is_some()
        || !v["arguments"]["game"].is_array()
        || !v["arguments"]["jvm"].is_array()
        || v["mainClass"].as_str() != Some("net.minecraft.client.main.Main")
        || v["minimumLauncherVersion"].as_u64().is_none_or(|n| n > 21)
    {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.unsupportedMinecraftMetadataGeneration"),
        ));
    }
    let major = v["javaVersion"]["majorVersion"]
        .as_u64()
        .filter(|n| matches!(n, 17 | 21 | 25))
        .ok_or_else(|| {
            error(
                "unsupportedEnvironment",
                ui_text!("errors.unsupportedJavaMajorVersion"),
            )
        })?;
    Ok(major as u32)
}

pub fn validate_installer(v: &Value, spec: &EnvironmentSpec) -> Result<()> {
    if v["spec"].as_u64() != Some(1)
        || v["minecraft"].as_str() != Some(&spec.minecraft)
        || !v["processors"].is_array()
        || !v["libraries"].is_array()
        || v.get("install").is_some()
    {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.unsupportedLoaderInstallerGeneration"),
        ));
    }
    component(text(v, "version")?)?;
    for processor in v["processors"].as_array().expect("已检查数组") {
        maven_path(text(processor, "jar")?)?;
        if !processor["args"].is_array() {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.unsupportedProcessorArguments"),
            ));
        }
    }
    Ok(())
}

pub fn validate_loader_profile(v: &Value, spec: &EnvironmentSpec) -> Result<()> {
    if v["inheritsFrom"].as_str() != Some(&spec.minecraft)
        || !v["libraries"].is_array()
        || !v["arguments"].is_object()
    {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.loaderEnvironmentUnsupportedOrMismatched"),
        ));
    }
    component(text(v, "id")?)?;
    let main = text(v, "mainClass")?;
    let correct = match spec.loader {
        LoaderKind::Fabric => {
            main == "net.fabricmc.loader.impl.launch.knot.KnotClient"
                || main == "net.fabricmc.loader.launch.knot.KnotClient"
        }
        LoaderKind::Forge | LoaderKind::NeoForge => matches!(
            main,
            "cpw.mods.bootstraplauncher.BootstrapLauncher"
                | "net.neoforged.bootstraplauncher.BootstrapLauncher"
                | "net.neoforged.fml.startup.Client"
                | "net.minecraftforge.bootstrap.ForgeBootstrap"
        ),
        _ => false,
    };
    if !correct {
        return Err(error(
            "unsupportedEnvironment",
            ui_text!("errors.unsupportedLoaderEntryPoint"),
        ));
    }
    let coordinate = match spec.loader {
        LoaderKind::Fabric => format!("net.fabricmc:fabric-loader:{}", spec.loader_version),
        LoaderKind::Forge => format!(
            "net.minecraftforge:fmlloader:{}-{}",
            spec.minecraft, spec.loader_version
        ),
        LoaderKind::NeoForge => format!("net.neoforged:neoforge:{}", spec.loader_version),
        _ => String::new(),
    };
    let library_match = v["libraries"]
        .as_array()
        .expect("已检查数组")
        .iter()
        .any(|lib| {
            lib["name"]
                .as_str()
                .is_some_and(|s| s == coordinate || s.starts_with(&format!("{coordinate}:")))
        });
    let args = v["arguments"]["game"].as_array();
    let argument = |name: &str| {
        args.and_then(|a| a.windows(2).find(|pair| pair[0].as_str() == Some(name)))
            .and_then(|pair| pair[1].as_str())
    };
    let exact = match spec.loader {
        LoaderKind::Fabric => library_match,
        LoaderKind::Forge => library_match,
        LoaderKind::NeoForge => {
            argument("--fml.neoForgeVersion") == Some(spec.loader_version.as_str())
                && argument("--fml.mcVersion") == Some(spec.minecraft.as_str())
        }
        _ => false,
    };
    if !exact {
        return Err(error(
            "integrity",
            ui_text!("errors.loaderVersionDiffersFromPackRequirement"),
        ));
    }
    Ok(())
}

fn verify_generated_outputs(install: &Value, game: &Path, cancel: &AtomicBool) -> Result<()> {
    for name in ["PATCHED", "MC_EXTRA"] {
        let Some(value) = install["data"].get(name) else {
            continue;
        };
        let coordinate = text(value, "client")?
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or_else(|| {
                error(
                    "unsupportedEnvironment",
                    ui_text!("errors.unknownInstallerOutputPathFormat"),
                )
            })?;
        let path = game.join("libraries").join(maven_path(coordinate)?);
        let checksum = install["data"]
            .get(format!("{name}_SHA"))
            .and_then(|v| v["client"].as_str())
            .map(|s| s.trim_matches('\''));
        if let Some(checksum) = checksum {
            if !modpack::valid_hash(checksum, 40) {
                return Err(error(
                    "integrity",
                    ui_text!("errors.invalidInstallerOutputDigest"),
                ));
            }
            files::verify(
                &path,
                &PackHashes {
                    sha1: Some(checksum.into()),
                    ..Default::default()
                },
                None,
                cancel,
            )?;
        } else {
            files::hashes(&path, cancel)?;
        }
    }
    Ok(())
}

pub fn libraries(profile: &Value, windows_version: &str) -> Result<Vec<EnvironmentResource>> {
    let libs = profile["libraries"].as_array().ok_or_else(|| {
        error(
            "invalidMetadata",
            ui_text!("errors.versionMetadataMissingLibraries"),
        )
    })?;
    if libs.len() > MAX_ENTRIES {
        return Err(error("packBudget", ui_text!("errors.tooManyLibraries")));
    }
    let mut result = Vec::new();
    for lib in libs {
        if !rules_allow(lib.get("rules"), windows_version)? {
            continue;
        }
        let coordinate = text(lib, "name")?;
        let expected_path = maven_path(coordinate)?;
        if let Some(downloads) = lib.get("downloads") {
            if let Some(artifact) = downloads.get("artifact") {
                let path = modpack::relative(text(artifact, "path")?)?;
                if path != expected_path {
                    return Err(error(
                        "invalidMetadata",
                        ui_text!("errors.libraryPathDiffersFromMavenCoordinates"),
                    ));
                }
                let mut item = resource(artifact, format!("libraries/{path}"))?;
                if artifact["url"].as_str() == Some("") {
                    item.url = String::new();
                }
                result.push(item);
            }
            if let Some(native) = lib["natives"]["windows"].as_str() {
                let classifier = native.replace("${arch}", "64");
                component(&classifier)?;
                let artifact = downloads["classifiers"].get(&classifier).ok_or_else(|| {
                    error(
                        "unsupportedEnvironment",
                        ui_text!("errors.missingWindowsX64Natives"),
                    )
                })?;
                let path = modpack::relative(text(artifact, "path")?)?;
                let mut item = resource(artifact, format!("libraries/{path}"))?;
                if artifact["url"].as_str() == Some("") {
                    item.url = String::new();
                }
                result.push(item);
            }
        } else {
            let base = lib["url"]
                .as_str()
                .unwrap_or("https://libraries.minecraft.net/");
            let url = format!("{}/{expected_path}", base.trim_end_matches('/'));
            super::http::validate_url(
                &reqwest::Url::parse(&url)
                    .map_err(|_| error("invalidMetadata", ui_text!("errors.invalidLibraryURL")))?,
                DownloadKind::Environment,
            )?;
            let hashes = if lib.get("sha1").is_some() {
                sha1(lib)?
            } else {
                PackHashes::default()
            };
            result.push(EnvironmentResource {
                path: format!("libraries/{expected_path}"),
                url,
                hashes,
                bytes: lib.get("size").map(|_| size(lib)).transpose()?,
            });
        }
    }
    let mut unique: BTreeMap<String, EnvironmentResource> = BTreeMap::new();
    for item in result {
        if let Some(previous) = unique.get(&item.path) {
            if previous.bytes != item.bytes
                || !files::matches(&previous.hashes, &item.hashes)
                || !files::matches(&item.hashes, &previous.hashes)
            {
                return Err(error(
                    "environmentConflict",
                    ui_text!("errors.conflictingLibraryDeclarations"),
                ));
            }
        } else {
            unique.insert(item.path.clone(), item);
        }
    }
    let result: Vec<_> = unique.into_values().collect();
    validate_resources(&result)?;
    Ok(result)
}

pub fn rules_allow(value: Option<&Value>, windows_version: &str) -> Result<bool> {
    let Some(value) = value else {
        return Ok(true);
    };
    let rules = value.as_array().ok_or_else(|| {
        error(
            "invalidMetadata",
            ui_text!("errors.libraryRulesMustBeAnArray"),
        )
    })?;
    let mut allowed = false;
    for rule in rules {
        let object = rule
            .as_object()
            .ok_or_else(|| error("invalidMetadata", ui_text!("errors.invalidLibraryRule")))?;
        if object
            .keys()
            .any(|k| !matches!(k.as_str(), "action" | "os" | "features"))
        {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.unknownLibraryCondition"),
            ));
        }
        let action = match text(rule, "action")? {
            "allow" => true,
            "disallow" => false,
            _ => {
                return Err(error(
                    "invalidMetadata",
                    ui_text!("errors.invalidLibraryRuleAction"),
                ));
            }
        };
        let mut matches = true;
        if let Some(os) = rule.get("os") {
            let os = os
                .as_object()
                .ok_or_else(|| error("invalidMetadata", ui_text!("errors.invalidOSRuleFormat")))?;
            for (key, value) in os {
                let value = value.as_str().ok_or_else(|| {
                    error(
                        "invalidMetadata",
                        ui_text!("errors.osConditionMustBeAString"),
                    )
                })?;
                matches &= match key.as_str() {
                    "name" => value == "windows",
                    "arch" => value == "x86_64" || value == "amd64",
                    "version" => regex::Regex::new(value)
                        .map_err(|_| {
                            error(
                                "invalidMetadata",
                                ui_text!("errors.invalidOSVersionPattern"),
                            )
                        })?
                        .is_match(windows_version),
                    _ => {
                        return Err(error(
                            "unsupportedEnvironment",
                            ui_text!("errors.unknownOSCondition"),
                        ));
                    }
                };
            }
        }
        if let Some(features) = rule.get("features") {
            for (feature, value) in features.as_object().ok_or_else(|| {
                error(
                    "invalidMetadata",
                    ui_text!("errors.invalidFeatureCondition"),
                )
            })? {
                // 标准客户端安装不启用演示、快捷启动及自定义分辨率等启动选项。
                if !matches!(
                    feature.as_str(),
                    "is_demo_user"
                        | "has_custom_resolution"
                        | "has_quick_plays_support"
                        | "is_quick_play_singleplayer"
                        | "is_quick_play_multiplayer"
                        | "is_quick_play_realms"
                ) {
                    return Err(error(
                        "unsupportedEnvironment",
                        ui_text!("errors.unknownClientFeatureCondition"),
                    ));
                }
                matches &= !value.as_bool().ok_or_else(|| {
                    error(
                        "invalidMetadata",
                        ui_text!("errors.featureConditionMustBeBoolean"),
                    )
                })?;
            }
        }
        if matches {
            allowed = action;
        }
    }
    Ok(allowed)
}

pub fn maven_path(coordinate: &str) -> Result<String> {
    let (coordinate, extension) = coordinate.split_once('@').unwrap_or((coordinate, "jar"));
    let parts: Vec<_> = coordinate.split(':').collect();
    if !(3..=4).contains(&parts.len()) {
        return Err(error(
            "invalidMetadata",
            ui_text!("errors.invalidMavenCoordinates"),
        ));
    }
    for part in &parts {
        component(part)?;
    }
    component(extension)?;
    let group = parts[0]
        .split('.')
        .map(component)
        .collect::<Result<Vec<_>>>()?
        .join("/");
    let classifier = parts.get(3).map(|c| format!("-{c}")).unwrap_or_default();
    modpack::relative(&format!(
        "{group}/{0}/{1}/{0}-{1}{classifier}.{extension}",
        parts[1], parts[2]
    ))
}

fn validate_resources(items: &[EnvironmentResource]) -> Result<()> {
    modpack::check_paths(items.iter().map(|r| r.path.as_str()))?;
    let total = items
        .iter()
        .try_fold(0u64, |sum, r| sum.checked_add(r.bytes.unwrap_or(0)))
        .ok_or_else(|| error("packBudget", ui_text!("errors.environmentSizeOverflow")))?;
    if items.len() > MAX_ENTRIES || total > MAX_EXPANDED {
        return Err(error(
            "packBudget",
            ui_text!("errors.environmentResourcesExceedLimit"),
        ));
    }
    Ok(())
}

pub fn read_json(path: &Path) -> Result<Value> {
    let mut bytes = Vec::new();
    files::open(path)?
        .take(MAX_MANIFEST + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err(error(
            "packBudget",
            ui_text!("errors.environmentMetadataTooLarge"),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        error(
            "invalidMetadata",
            ui_text!("errors.environmentMetadataIsNotJSON"),
        )
    })
}
fn zip_json(zip: &mut zip::ZipArchive<fs::File>, name: &str) -> Result<Value> {
    let entry = zip.by_name(name).map_err(|_| {
        error(
            "unsupportedEnvironment",
            ui_text!("errors.installerMissingEnvironmentMetadata"),
        )
    })?;
    let mut bytes = Vec::new();
    entry.take(MAX_MANIFEST + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST {
        return Err(error(
            "packBudget",
            ui_text!("errors.installerMetadataTooLarge"),
        ));
    }
    serde_json::from_slice(&bytes).map_err(|_| {
        error(
            "invalidMetadata",
            ui_text!("errors.invalidInstallerMetadata"),
        )
    })
}
fn resource(v: &Value, path: String) -> Result<EnvironmentResource> {
    Ok(EnvironmentResource {
        path: modpack::relative(&path)?,
        url: v["url"]
            .as_str()
            .ok_or_else(|| error("invalidMetadata", ui_text!("errors.missingResourceURL")))?
            .into(),
        hashes: sha1(v)?,
        bytes: Some(size(v)?),
    })
}
fn sha1(v: &Value) -> Result<PackHashes> {
    let hash = text(v, "sha1")?;
    if !modpack::valid_hash(hash, 40) {
        return Err(error(
            "integrity",
            ui_text!("errors.invalidOfficialResourceSHA1"),
        ));
    }
    Ok(PackHashes {
        sha1: Some(hash.into()),
        ..Default::default()
    })
}
fn size(v: &Value) -> Result<u64> {
    v["size"]
        .as_u64()
        .filter(|n| *n <= modpack::MAX_FILE)
        .ok_or_else(|| {
            error(
                "packBudget",
                ui_text!("errors.invalidOrExcessiveEnvironmentFileSize"),
            )
        })
}
fn has_hash(hash: &PackHashes) -> bool {
    hash.sha1.is_some() || hash.sha256.is_some() || hash.sha512.is_some()
}
fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    modpack::string(v, key).map_err(|_| {
        error(
            "invalidMetadata",
            format!(ui_text!("errors.missingEnvironmentField"), key = key),
        )
    })
}
pub fn component(value: &str) -> Result<&str> {
    if modpack::relative(value)? != value || value.contains('/') {
        return Err(error(
            "invalidMetadata",
            ui_text!("errors.useOneValidPathSegmentForEnvironment"),
        ));
    }
    Ok(value)
}
fn existing_parents(root: &Path, path: &str) -> Result<Vec<fs::File>> {
    let mut current = root.to_owned();
    let mut guards = vec![crate::storage::platform::directory_guard(root)?];
    let path = modpack::relative(path)?;
    let parts: Vec<_> = path.split('/').collect();
    for part in &parts[..parts.len() - 1] {
        current.push(part);
        guards.push(crate::storage::platform::directory_guard(&current)?);
    }
    Ok(guards)
}
pub fn check_space(path: &Path, required: u64) -> Result<()> {
    if crate::storage::platform::available_space(path)? < required {
        return Err(error(
            "insufficientSpace",
            ui_text!("errors.insufficientDestinationSpace"),
        ));
    }
    Ok(())
}
fn write_exact(root: &Path, path: &str, bytes: &[u8], cancel: &AtomicBool) -> Result<()> {
    files::cancelled(cancel)?;
    let _guards = files::mkdir_parents(root, path)?;
    let destination = files::child(root, path)?;
    if destination.exists() {
        let mut existing = Vec::new();
        files::open(&destination)?
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut existing)?;
        if existing != bytes {
            return Err(error(
                "environmentConflict",
                format!(
                    ui_text!("errors.stagedEnvironmentMetadataChanged"),
                    path = path
                ),
            ));
        }
        return Ok(());
    }
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(destination)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}
