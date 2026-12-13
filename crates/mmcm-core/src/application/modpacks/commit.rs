//! 新实例的同卷暂存、共享资源发布与 Catalog 登记。
use super::{
    archive::DirectorySnapshot,
    environment::{
        InstalledEnvironment, compatible_asset_index, component, is_asset_index, loader_profile_id,
        read_json, validate_loader_profile,
    },
    files::{self, FileStamp},
    http::PackHttp,
    parallel,
    recovery::Recovery,
    repair::{self, RepairOffer, RepairOffers, Replacement},
    session::Job,
};
use crate::{
    adapters::modpack::{MAX_EXPANDED, Result, error, relative},
    application::{library::LibraryService, library_error::display},
    domain::*,
    storage::{catalog::CatalogStore, platform},
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn verification_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(4)
}

/// BootstrapLauncher 按文件名前缀排除类路径项。实例 ID 和共享客户端 JAR 的名称可以不同。
fn exclude_shared_client(profile: &mut serde_json::Value) {
    let (Some(id), Some(jar)) = (profile["id"].as_str(), profile["jar"].as_str()) else {
        return;
    };
    if id == jar {
        return;
    }
    let filename = format!("{jar}.jar");
    let Some(args) = profile
        .pointer_mut("/arguments/jvm")
        .and_then(|args| args.as_array_mut())
    else {
        return;
    };
    let update = |arg: &mut serde_json::Value| {
        if let Some(text) = arg.as_str()
            && let Some(filters) = text.strip_prefix("-DignoreList=")
            && !filters.is_empty()
            && !filters
                .trim_end_matches(',')
                .split(',')
                .any(|prefix| filename.starts_with(prefix))
        {
            *arg = serde_json::Value::String(format!("{},{filename}", text.trim_end_matches(',')));
        }
    };
    for arg in args {
        if let Some(value) = arg.get_mut("value") {
            if let Some(values) = value.as_array_mut() {
                values.iter_mut().for_each(&update);
            } else {
                update(value);
            }
        } else {
            update(arg);
        }
    }
}

pub struct ImportTarget {
    store: CatalogStore,
    root_id: String,
    root: PathBuf,
    root_identity: String,
    versions_identity: String,
    _root_guard: fs::File,
    _versions_guard: fs::File,
    stage_guard: Option<fs::File>,
    stage: Option<tempfile::TempDir>,
    control: PathBuf,
    id: String,
    name: String,
    spec: EnvironmentSpec,
}

impl ImportTarget {
    pub fn prepare(
        library: &LibraryService,
        root_id: &str,
        id: &str,
        name: &str,
        spec: &EnvironmentSpec,
    ) -> Result<Self> {
        component(id)?;
        if id.len() > 150
            || id.eq_ignore_ascii_case(&spec.minecraft)
            || id.eq_ignore_ascii_case(&loader_profile_id(spec)?)
            || name.trim().is_empty()
            || name.len() > 256
        {
            return Err(error(
                "invalidInstance",
                ui_text!("errors.invalidInstanceNameOrFolderIDUse"),
            ));
        }
        let store = library.catalog_store();
        let dirs = store.directories()?;
        let root_record = dirs
            .game_roots
            .iter()
            .find(|r| r.id == root_id && r.isolated)
            .ok_or_else(|| {
                error(
                    "invalidRoot",
                    ui_text!("errors.selectARegisteredIsolatedGameRoot"),
                )
            })?;
        let root = PathBuf::from(&root_record.directory);
        let root_guard = platform::directory_guard(&root)?;
        let versions = root.join("versions");
        let versions_guard = platform::directory_guard(&versions)?;
        let root_identity = platform::identity(&root_guard)?;
        let versions_identity = platform::identity(&versions_guard)?;
        check_destination(&versions.join(id), &dirs.instances)?;
        let stage = tempfile::Builder::new()
            .prefix(".mmcm-pack-")
            .tempdir_in(&root)?;
        fs::create_dir(stage.path().join("instance"))?;
        let controls = library.data_paths().data_root().join("pack-staging");
        fs::create_dir_all(&controls)?;
        let _control_guard = platform::directory_guard(&controls)?;
        let control = controls.join(format!("{}.json", uuid::Uuid::new_v4()));
        let mut record = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&control)?;
        record.write_all(&serde_json::to_vec(&serde_json::json!({"rootId":root_id,"rootIdentity":root_identity,"versionsIdentity":versions_identity,"staging":stage.path(),"destination":versions.join(id)}))?)?;
        record.sync_all()?;
        Ok(Self {
            store,
            root_id: root_id.into(),
            root,
            root_identity,
            versions_identity,
            _root_guard: root_guard,
            _versions_guard: versions_guard,
            stage_guard: Some(platform::directory_guard(stage.path())?),
            stage: Some(stage),
            control,
            id: id.into(),
            name: name.trim().into(),
            spec: spec.clone(),
        })
    }
    pub fn work(&self) -> &Path {
        self.stage.as_ref().expect("活动暂存目录").path()
    }
    pub fn instance(&self) -> PathBuf {
        self.work().join("instance")
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn directory_id(&self) -> &str {
        &self.id
    }

    pub(super) fn repair_environment(
        &self,
        offer: &RepairOffer,
        http: &PackHttp,
        job: &Job,
    ) -> Result<Option<PathBuf>> {
        validate_shared(&offer.path, &self.spec.minecraft)?;
        let work = tempfile::Builder::new()
            .prefix(".repair-")
            .tempdir_in(self.work())?;
        let replacement = work.path().join("replacement");
        offer.prepare(http, &replacement, job)?;
        let write = self.store.write()?;
        let _root_lease = platform::DirectoryMutex::acquire("Instance", &self.root_identity)?;
        let catalog = write.snapshot()?;
        let root = catalog
            .game_roots
            .iter()
            .find(|r| r.id == self.root_id && r.isolated)
            .ok_or_else(|| {
                error(
                    "stalePlan",
                    ui_text!("errors.gameRootUnregisteredOrIsolationChanged"),
                )
            })?;
        if platform::identity(&platform::directory_guard(Path::new(&root.directory))?)?
            != self.root_identity
        {
            return Err(error(
                "stalePlan",
                ui_text!("errors.gameRootIdentityChanged"),
            ));
        }
        offer.install(&self.root, &replacement, &job.cancel)
    }

    pub fn commit(
        &self,
        installed: &InstalledEnvironment,
        cancel: &AtomicBool,
    ) -> Result<(String, ChangeScope)> {
        self.commit_import(installed, None, cancel, None, None)
    }
    pub(super) fn commit_import(
        &self,
        installed: &InstalledEnvironment,
        environment_report: Option<&[u8]>,
        cancel: &AtomicBool,
        repairs: Option<&RepairOffers>,
        recovery: Option<&Recovery>,
    ) -> Result<(String, ChangeScope)> {
        self.publish(
            installed,
            environment_report,
            cancel,
            repairs,
            recovery,
            |_| {},
        )
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_commit(
        &self,
        installed: &InstalledEnvironment,
        cancel: &AtomicBool,
        after_publish: impl FnOnce(&Path),
    ) -> Result<(String, ChangeScope)> {
        self.publish(installed, None, cancel, None, None, after_publish)
    }
    fn publish(
        &self,
        installed: &InstalledEnvironment,
        environment_report: Option<&[u8]>,
        cancel: &AtomicBool,
        repairs: Option<&RepairOffers>,
        recovery: Option<&Recovery>,
        after_publish: impl FnOnce(&Path),
    ) -> Result<(String, ChangeScope)> {
        files::cancelled(cancel)?;
        let stage = self.instance();
        let mut profile = self.launch_profile(installed)?;
        if matches!(self.spec.loader, LoaderKind::Forge | LoaderKind::NeoForge) {
            exclude_shared_client(&mut profile);
        }
        if let Some(index) = &installed.asset_index_override {
            profile["assets"] = index["id"].clone();
            profile["assetIndex"] = index.clone();
        }
        let profile = serde_json::to_vec_pretty(&profile)?;
        let stage_identity = platform::identity(&platform::directory_guard(&stage)?)?;
        let write = self.store.write()?;
        let _root_lease = platform::DirectoryMutex::acquire("Instance", &self.root_identity)?;
        let mut catalog = write.snapshot()?;
        let root = catalog
            .game_roots
            .iter()
            .find(|r| r.id == self.root_id && r.isolated)
            .ok_or_else(|| {
                error(
                    "stalePlan",
                    ui_text!("errors.gameRootUnregisteredOrIsolationChanged"),
                )
            })?;
        if platform::identity(&platform::directory_guard(Path::new(&root.directory))?)?
            != self.root_identity
            || platform::identity(&platform::directory_guard(&self.root.join("versions"))?)?
                != self.versions_identity
        {
            return Err(error(
                "stalePlan",
                ui_text!("errors.gameRootIdentityChanged"),
            ));
        }
        let destination = self.root.join("versions").join(&self.id);
        check_destination(&destination, &catalog.instances)?;
        let environment_root = self.work().join("game");
        let classify = |path: &str, e: CommandError| match recovery {
            Some(recovery) => recovery.file_error(path, e),
            None => e,
        };
        // 已有同名资源一律先核对，避免检测到冲突前就发布其他新资源。
        let checked = parallel::map(
            &installed.shared,
            verification_workers(),
            cancel,
            |(path, hash, size)| {
                validate_shared(path, &self.spec.minecraft)?;
                let target = files::child(&self.root, path)?;
                let staged = files::child(&environment_root, path)?;
                if target.try_exists()? {
                    let _guards = read_parents(&self.root, path)?;
                    return verify_existing(&target, path, &staged, hash, *size, cancel, repairs)
                        .map(Some)
                        .map_err(|e| classify(path, e));
                }
                files::verify(&staged, hash, Some(*size), cancel)?;
                Ok(None)
            },
        )?;
        for ((path, hash, size), was_existing) in installed.shared.iter().zip(checked) {
            files::cancelled(cancel)?;
            let _guards = files::mkdir_parents(&self.root, path)?;
            let target = files::child(&self.root, path)?;
            let staged = files::child(&environment_root, path)?;
            if target.try_exists()? {
                let locked = files::open(&target)?;
                let current = FileStamp::read(&locked)?;
                if current.changed.is_none() || was_existing.as_ref() != Some(&current) {
                    verify_existing(&target, path, &staged, hash, *size, cancel, repairs)
                        .map_err(|e| classify(path, e))?;
                }
                continue;
            }
            if was_existing.is_some() {
                // 已有文件在发布前消失，这次需要发布暂存内容。
                files::verify(&staged, hash, Some(*size), cancel)?;
            }
            if let Err(failure) = platform::install_new(&target, &staged) {
                if !target.try_exists()? {
                    return Err(failure.into());
                }
                verify_existing(&target, path, &staged, hash, *size, cancel, repairs)
                    .map_err(|e| classify(path, e))?;
            }
        }
        files::cancelled(cancel)?;
        for (name, bytes) in [
            (format!("{}.json", self.id), Some(profile.as_slice())),
            ("MMCM-环境安装说明.json".into(), environment_report),
        ] {
            if let Some(bytes) = bytes {
                write_generated(&stage.join(&name), bytes)?;
            }
        }
        // 最终实例只做一次内容摘要，作为登记失败时对照的快照。
        let shape = DirectorySnapshot::capture(&stage, cancel)?;
        let before = parallel::map(&shape.files, verification_workers(), cancel, |path| {
            let mut file = files::open(&files::child(&stage, path)?)?;
            let stamp = FileStamp::read(&file)?;
            let (hashes, size) = files::digest(&mut file, cancel, &mut |_, _| {})?;
            if size != stamp.bytes {
                return Err(error(
                    "sourceChanged",
                    ui_text!("errors.instanceFilesChangedBeforePublishing"),
                ));
            }
            Ok((hashes, stamp))
        })?;
        if before.iter().map(|entry| entry.1.bytes).sum::<u64>() > MAX_EXPANDED {
            return Err(error(
                "packBudget",
                ui_text!("errors.folderExceedsSizeLimit"),
            ));
        }
        shape.verify(cancel)?;
        for (path, (hashes, stamp)) in shape.files.iter().zip(&before) {
            files::cancelled(cancel)?;
            let path = files::child(&stage, path)?;
            if FileStamp::read(&files::open(&path)?)? != *stamp {
                return Err(error(
                    "sourceChanged",
                    ui_text!("errors.instanceFilesChangedBeforePublishing"),
                ));
            }
            if stamp.changed.is_none() {
                files::verify(&path, hashes, Some(stamp.bytes), cancel)?;
            }
        }
        check_destination(&destination, &catalog.instances)?;
        platform::install_new(&destination, &stage)?;
        after_publish(&destination);
        // 目录发布后的取消在下一安全点生效，不能把登记成功的实例回报为已取消。
        let id = uuid::Uuid::new_v4().to_string();
        let revision = catalog.revision;
        let registered = (|| {
            catalog.revision = revision.checked_add(1).ok_or_else(|| {
                error(
                    "catalogRevision",
                    ui_text!("errors.folderRevisionLimitReached"),
                )
            })?;
            catalog.instances.push(ManagedInstance {
                id: id.clone(),
                name: self.name.clone(),
                directory: display(&destination),
                mods_directory: display(&destination.join("mods")),
                environment: InstanceEnvironment {
                    minecraft_version: Some(self.spec.minecraft.clone()),
                    loader: self.spec.loader,
                    loader_version: Some(self.spec.loader_version.clone()),
                    side: RuntimeSide::Client,
                    manual: !installed.complete,
                    evidence: vec![
                        if installed.complete {
                            ui_text!("backend.exactModpackEnvironmentAndInstalledFiles")
                        } else {
                            ui_text!("backend.registeredAsDeclaredCompleteSetupManually")
                        }
                        .into(),
                    ],
                },
            });
            catalog
                .game_roots
                .iter_mut()
                .find(|r| r.id == self.root_id)
                .expect("已在写锁内复核")
                .instance_ids
                .push(id.clone());
            write.commit(revision, &catalog)
        })();
        if let Err(failure) = registered {
            let restore = (|| -> Result<()> {
                let not_cancelled = AtomicBool::new(false);
                let guard = platform::directory_guard(&destination)?;
                if platform::identity(&guard)? != stage_identity {
                    return Err(error(
                        "sourceChanged",
                        ui_text!("errors.publishedFolderIdentityChanged"),
                    ));
                }
                let now = DirectorySnapshot::capture(&destination, &not_cancelled)?;
                if shape.directories != now.directories || shape.files != now.files {
                    return Err(error(
                        "sourceChanged",
                        ui_text!("errors.publishedInstanceChangedExternally"),
                    ));
                }
                for (path, (hashes, stamp)) in shape.files.iter().zip(&before) {
                    files::verify(
                        &files::child(&destination, path)?,
                        hashes,
                        Some(stamp.bytes),
                        &not_cancelled,
                    )?;
                }
                drop(guard);
                platform::install_new(&stage, &destination)?;
                Ok(())
            })();
            if let Err(restore) = restore {
                let mut e = error(
                    "rollbackIncomplete",
                    format!(
                        ui_text!("errors.registrationFailedCouldNotRollBackInstance"),
                        failure = failure,
                        restore = restore
                    ),
                );
                e.residuals = vec![
                    display(&destination),
                    display(self.work()),
                    display(&self.control),
                ];
                return Err(e);
            }
            return Err(failure);
        }
        Ok((
            id.clone(),
            ChangeScope {
                revision: Some(catalog.revision),
                instance_ids: vec![id],
                instance_files_changed: true,
                directories_changed: true,
                catalog: true,
                ..Default::default()
            },
        ))
    }

    fn launch_profile(&self, installed: &InstalledEnvironment) -> Result<serde_json::Value> {
        if let Some(profile) = &installed.instance_profile {
            if profile["id"].as_str() == Some(&self.id)
                && profile["inheritsFrom"].as_str() == Some(&self.spec.minecraft)
            {
                return Ok(profile.clone());
            }
            return Err(error(
                "integrity",
                ui_text!("errors.installerOutputOutsideTargetInstance"),
            ));
        }
        if installed.complete {
            return Err(error(
                "integrity",
                ui_text!("errors.completeEnvironmentMissingVersionEntry"),
            ));
        }
        let parent = loader_profile_id(&self.spec)?;
        let loader_json = self
            .root
            .join("versions")
            .join(&parent)
            .join(format!("{parent}.json"));
        if let Ok(mut profile) = read_json(&loader_json)
            && profile["id"].as_str() == Some(&parent)
            && validate_loader_profile(&profile, &self.spec).is_ok()
        {
            profile["id"] = serde_json::json!(self.id);
            profile["jar"] = serde_json::json!(self.spec.minecraft);
            return Ok(profile);
        }
        // 资源未补齐时，实例入口仍引用确切的加载器父版本。
        Ok(serde_json::json!({
            "id": self.id, "type": "release",
            "inheritsFrom": parent, "jar": self.spec.minecraft,
        }))
    }

    /// 遇到进程或回退残留时保留材料，其他结果同步清理暂存并报告清理失败。
    pub fn finish(mut self, mut result: Result<PackOutcome>) -> Result<PackOutcome> {
        let stage = self.stage.take().expect("活动暂存目录");
        drop(self.stage_guard.take());
        if let Err(e) = &mut result
            && matches!(e.code.as_str(), "rollbackIncomplete" | "processResidual")
        {
            e.residuals.push(display(&stage.keep()));
            e.residuals.push(display(&self.control));
            e.residuals.sort();
            e.residuals.dedup();
            return result;
        }
        let path = stage.path().to_owned();
        if let Err(failure) = stage.close().and_then(|()| fs::remove_file(&self.control)) {
            let paths = vec![display(&path), display(&self.control)];
            let message = format!(ui_text!("errors.stagingCleanupFailed"), failure = failure);
            match &mut result {
                Ok(outcome) => {
                    outcome.warnings.push(message);
                    outcome.residuals.extend(paths);
                }
                Err(e) => {
                    e.message.push_str(&format!("。{message}"));
                    e.ui = crate::domain::UiMessage::describe(&e.message);
                    e.residuals.extend(paths);
                }
            }
        }
        result
    }
}

fn write_generated(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                error(
                    "packReservedPath",
                    ui_text!("errors.packContentConflictsWithAGeneratedFile"),
                )
            } else {
                e.into()
            }
        })?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn check_destination(path: &Path, instances: &[ManagedInstance]) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => {
            return Err(error(
                "instanceExists",
                ui_text!("errors.instanceFolderExistsChooseAnotherFolderID"),
            ));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if instances
        .iter()
        .any(|i| i.directory.eq_ignore_ascii_case(&display(path)))
    {
        return Err(error(
            "instanceExists",
            ui_text!("errors.instanceFolderAlreadyRegistered"),
        ));
    }
    Ok(())
}
fn validate_shared(path: &str, mc: &str) -> Result<()> {
    let safe = relative(path)?;
    if safe != path
        || !(path.starts_with("libraries/")
            || path.starts_with("assets/")
            || path == format!("versions/{mc}/{mc}.json")
            || path == format!("versions/{mc}/{mc}.jar"))
    {
        return Err(error(
            "packReservedPath",
            ui_text!("errors.invalidSharedOutput"),
        ));
    }
    Ok(())
}
fn verify_existing(
    path: &Path,
    relative: &str,
    staged: &Path,
    hash: &PackHashes,
    size: u64,
    cancel: &AtomicBool,
    repairs: Option<&RepairOffers>,
) -> Result<FileStamp> {
    let locked = files::open(path)?;
    let stamp = FileStamp::read(&locked)?;
    let result = repair::check_shared(
        path,
        relative,
        hash,
        Some(size),
        cancel,
        repairs
            .filter(|_| staged.is_file())
            .map(|offers| (offers, Replacement::VerifiedStaging(staged.to_owned()))),
    );
    if let Err(issue) = result
        && (issue.code != "sharedResourceConflict"
            || !is_asset_index(relative)
            || !staged.is_file()
            || files::verify(staged, hash, Some(size), cancel).is_err()
            || !compatible_asset_index(path, staged))
    {
        return Err(issue);
    }
    Ok(stamp)
}
fn read_parents(root: &Path, path: &str) -> Result<Vec<fs::File>> {
    let mut current = root.to_owned();
    let mut guards = vec![platform::directory_guard(root)?];
    for part in path.split('/').take(path.split('/').count() - 1) {
        current.push(part);
        guards.push(platform::directory_guard(&current)?);
    }
    Ok(guards)
}
