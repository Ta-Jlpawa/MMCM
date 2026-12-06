use super::{
    archive,
    cache::CacheAttempt,
    commit::ImportTarget,
    environment::{
        EnvironmentDescription, EnvironmentInstaller, InstallHooks, InstallPolicy, InstallTarget,
        InstalledEnvironment, loader_profile_id,
    },
    files,
    http::PackHttp,
    java::JavaManager,
    parallel, planning,
    recovery::{Part, Recovery},
    repair::{RepairOffer, RepairOffers},
    session::{Job, PackService},
};
use crate::{
    adapters::modpack::{self, Result, error},
    application::{
        mod_provider::{FixedPackFile, PackContentKind},
        online_store::OnlineStore,
    },
    domain::*,
};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const RESOLVE_PHASE: &str = "解析固定平台文件";
const ACQUIRE_PHASE: &str = "获取整合包指定文件";
const COMMIT_PHASE: &str = "发布并登记实例";
const ENVIRONMENT_IMPACT: &str =
    "环境补齐前，启动器可能无法启动实例，或游戏可能缺少音效、纹理等原版资源。";

struct ImportEnvironment {
    installer: EnvironmentInstaller,
    repairs: RepairOffers,
    recovery: Recovery,
    description: Option<EnvironmentDescription>,
    skipped_java: bool,
}

#[derive(PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportIssue {
    phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    code: String,
    detail: String,
    possible_consequences: &'static str,
    action: &'static str,
}

impl ImportIssue {
    fn record(self, issues: &mut Vec<Self>) {
        if !issues.contains(&self) {
            issues.push(self);
        }
    }
}

pub(super) fn execute(
    service: &PackService,
    job: &Job,
    archive: archive::ImportArchive,
    mut pack: PackDefinition,
    options: PackExecuteOptions,
) -> Result<PackOutcome> {
    let PackExecuteOptions::Import {
        root_id,
        directory_id,
        name,
        optional_ids,
        java_selection,
        settings,
    } = options
    else {
        return Err(error("invalidState", "需要导入选项"));
    };
    if optional_ids
        .iter()
        .any(|id| !pack.files.iter().any(|f| &f.id == id && !f.required))
    {
        return Err(error("invalidEntry", "可选条目已变化"));
    }
    let selected: BTreeSet<_> = optional_ids.into_iter().collect();
    pack.files
        .retain(|f| f.required || selected.contains(&f.id));
    job.phase(PackState::Acquiring, "校验整合包来源");
    let (input, hash) = archive.verify(&job.cancel, |n, total| {
        job.progress("校验整合包来源", n, total)
    })?;
    pack.archive_sha256 = hash;
    let cache = CacheAttempt::open(service.library.data_paths().data_root());
    let mut service = service.clone();
    service.http = service.http.with_import_settings(settings);
    match &cache {
        Ok(attempt) => service.http = service.http.with_recent(attempt.cache()),
        Err(failure) => pack
            .warnings
            .push(format!("本次无法使用整合包缓存。{}", failure.message)),
    }
    let mut result = (|| {
        let target = ImportTarget::prepare(
            &service.library,
            &root_id,
            &directory_id,
            &name,
            &pack.environment,
        )?;
        let result = run(
            &service,
            job,
            &target,
            input,
            pack,
            java_selection.as_deref(),
            settings,
        );
        target.finish(result)
    })();
    if let (Ok(attempt), Err(failure)) = (cache, &mut result)
        && let Err(cache_error) = attempt.publish()
    {
        failure
            .message
            .push_str(&format!("\n未能更新本次导入缓存。{}", cache_error.message));
    }
    result
}

fn run(
    service: &PackService,
    job: &Job,
    target: &ImportTarget,
    archive: fs::File,
    mut pack: PackDefinition,
    java_selection: Option<&str>,
    settings: PackImportSettings,
) -> Result<PackOutcome> {
    let mut warnings = pack.warnings.clone();
    let mut issues = Vec::new();
    let mut skipped = Vec::new();
    let mut remote = BTreeMap::new();
    resolve(
        service,
        job,
        &mut pack,
        &mut remote,
        &mut skipped,
        &mut issues,
    )?;
    let skipped_ids: BTreeSet<_> = skipped.iter().map(|m| m.id.clone()).collect();
    let files = planning::finalize_paths(
        pack.files
            .iter()
            .filter(|f| !skipped_ids.contains(&f.id))
            .cloned()
            .collect(),
    )?;
    let entry_name = format!("{}.json", target.directory_id()).to_lowercase();
    if files.iter().any(|f| {
        f.path
            .split('/')
            .next()
            .is_some_and(|v| v.to_lowercase() == entry_name)
    }) {
        return Err(error("packReservedPath", "整合包试图写入实例版本入口"));
    }
    job.plan_downloads(
        files
            .iter()
            .filter(|file| !matches!(file.source, PackFileSource::Embedded { .. }))
            .filter_map(|file| {
                // 缓存候选稍后完整校验，确需重新下载时再计入队列。
                let cached = service.http.recent().is_some_and(|cache| {
                    proof(file, &remote).is_ok_and(|(hashes, _)| cache.has_candidate(&hashes))
                });
                (!cached).then_some((file.path.as_str(), file.size))
            }),
    );
    let mut environment = ImportEnvironment {
        installer: EnvironmentInstaller {
            http: service.http.clone(),
            windows_version: windows_version()?,
        },
        repairs: RepairOffers::default(),
        recovery: Recovery::default(),
        description: None,
        skipped_java: false,
    };
    let mut installed = loop {
        match install_environment(
            service,
            job,
            target,
            &mut environment,
            &pack.environment,
            java_selection,
            settings,
        ) {
            Err(issue) if can_skip_environment(&issue) => {
                let part = environment.recovery.take(&issue);
                if handle_environment_issue(
                    job,
                    &mut issues,
                    &issue,
                    &part,
                    environment.repairs.take(&issue.message),
                    target,
                    &service.http,
                )? {
                    match &part {
                        Part::File(path) => job.omit_download(path),
                        Part::Java => job.omit_download("受管 Java"),
                        _ => {}
                    }
                    environment.recovery.ignore(part);
                }
            }
            result => {
                let mut installed = result?;
                if environment.recovery.incomplete() {
                    installed.complete = false;
                    installed
                        .warnings
                        .push("已跳过受影响的环境安装。请按环境安装说明补装。".into());
                }
                for warning in &installed.warnings {
                    ImportIssue {
                        phase: "检查环境安装结果".into(),
                        path: None,
                        code: "environmentIncomplete".into(),
                        detail: warning.clone(),
                        possible_consequences: ENVIRONMENT_IMPACT,
                        action: "需要补装",
                    }
                    .record(&mut issues);
                }
                break installed;
            }
        }
    };
    job.phase(PackState::Acquiring, "展开包内文件");
    archive::extract_entries(
        archive,
        &files,
        &target.instance(),
        &job.cancel,
        &mut |n, t| job.progress("展开包内文件", n, t),
    )?;
    acquire(
        service,
        job,
        target,
        &files,
        &remote,
        &mut skipped,
        &mut issues,
    )?;
    if let Some(report) = planning::missing_report(
        &pack,
        &skipped,
        &crate::application::online_store::now().to_string(),
    )? {
        let mut file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(target.instance().join(modpack::MISSING_REPORT))?;
        file.write_all(&serde_json::to_vec_pretty(&report)?)?;
        file.sync_all()?;
    }
    let (id, scope) = loop {
        let report = if installed.complete && issues.is_empty() {
            None
        } else {
            let environment_warnings = pack
                .warnings
                .iter()
                .chain(&installed.warnings)
                .collect::<Vec<_>>();
            Some(serde_json::to_vec_pretty(&serde_json::json!({
                "environment": pack.environment,
                "loaderVersionId": loader_profile_id(&pack.environment)?,
                "warnings": environment_warnings,
                "issues": issues,
                "automaticInstallation": settings,
            }))?)
        };
        job.phase(PackState::Committing, COMMIT_PHASE);
        match target.commit_import(
            &installed,
            report.as_deref(),
            &job.cancel,
            settings
                .auto_install_minecraft
                .then_some(&environment.repairs),
            Some(&environment.recovery),
        ) {
            Err(issue) if issue.code == "sharedResourceConflict" => {
                let part = environment.recovery.take(&issue);
                if handle_environment_issue(
                    job,
                    &mut issues,
                    &issue,
                    &part,
                    environment.repairs.take(&issue.message),
                    target,
                    &service.http,
                )? {
                    let path = part
                        .path()
                        .ok_or_else(|| error("internal", "无法定位冲突的共享文件"))?;
                    installed.shared.retain(|(relative, _, _)| relative != path);
                    if installed
                        .asset_index_override
                        .as_ref()
                        .and_then(|v| v["id"].as_str())
                        .is_some_and(|id| path == format!("assets/indexes/{id}.json"))
                    {
                        installed.asset_index_override = None;
                    }
                    installed.complete = false;
                    installed.warnings.push(format!(
                        "已跳过受影响的环境文件 {path}。请按环境安装说明补装。"
                    ));
                }
            }
            result => break result?,
        }
    };
    warnings.extend(installed.warnings);
    Ok(PackOutcome {
        instance_id: Some(id),
        output: None,
        java_path: installed.java.map(|p| p.display().to_string()),
        skipped_mods: skipped,
        warnings,
        residuals: vec![],
        scope,
    })
}

fn install_environment(
    service: &PackService,
    job: &Job,
    target: &ImportTarget,
    operation: &mut ImportEnvironment,
    environment: &EnvironmentSpec,
    java_selection: Option<&str>,
    settings: PackImportSettings,
) -> Result<InstalledEnvironment> {
    let installer = &operation.installer;
    let recovery = &operation.recovery;
    job.phase(PackState::Installing, "读取官方环境描述");
    recovery.stage(Part::Description);
    if operation.description.is_none() && !recovery.skips(&Part::Description) {
        operation.description = if settings.auto_install_minecraft || settings.auto_download_java {
            Some(installer.describe(environment, &job.cancel)?)
        } else if settings.auto_install_loader {
            installer.describe_existing(environment, target.root())?
        } else {
            None
        };
    }
    let description = operation.description.as_ref();
    let java = JavaManager {
        http: installer.http.clone(),
        data: service.library.data_paths().data_root().to_owned(),
    };
    job.phase(PackState::Installing, "检查 Java 运行时");
    recovery.stage(Part::Java);
    let explicit = java_selection
        .filter(|_| !recovery.skips(&Part::Java))
        .map(|id| service.selected_path(id, PackPicker::Java))
        .transpose()?;
    let mut path = if let Some(description) = description.filter(|_| !recovery.skips(&Part::Java)) {
        java.find(
            description.java_major,
            explicit.as_deref(),
            target.work(),
            &job.cancel,
        )?
    } else {
        None
    };
    let mut skipped_java = recovery.skips(&Part::Java) || operation.skipped_java;
    while path.is_none()
        && settings.auto_download_java
        && !skipped_java
        && let Some(description) = description
    {
        let major = description.java_major;
        let offer = java.offer(major, &job.cancel)?;
        match job.ask(PackQuestion::Java {
            offer: offer.public.clone(),
        })? {
            PackDecision::DownloadJava => {
                job.phase(PackState::Installing, "安装受管 Java");
                path = Some(java.install_for_import(&offer, target.work(), job)?);
            }
            PackDecision::UseJava { selection } => {
                job.phase(PackState::Installing, "检查已选 Java 运行时");
                let selected = service.selected_path(&selection, PackPicker::Java)?;
                path = java.find(major, Some(&selected), target.work(), &job.cancel)?;
            }
            PackDecision::SkipJava => {
                skipped_java = true;
                operation.skipped_java = true;
                break;
            }
            _ => return Err(error("invalidDecision", "运行时选择无效")),
        }
    }

    job.phase(PackState::Installing, "安装游戏环境");
    let mut installed = installer.install_with_repairs(
        description,
        InstallPolicy {
            spec: environment,
            settings,
            java: path.as_deref(),
        },
        InstallTarget {
            stage: target.work(),
            shared_root: target.root(),
            directory_id: target.directory_id(),
        },
        &job.cancel,
        &mut |file, n, t| job.file_progress(file, n, t),
        Some(InstallHooks {
            job,
            repairs: &operation.repairs,
            recovery,
        }),
    )?;
    if path.is_none()
        && let Some(description) = description
    {
        let reason = if skipped_java {
            "已跳过 Java 下载"
        } else {
            "自动下载 Java 已关闭"
        };
        installed.warnings.push(format!(
            "未找到 Java {} x64，{reason}，请自行准备所需运行时。",
            description.java_major,
        ));
    }
    Ok(installed)
}

type RemoteMap = BTreeMap<String, FixedPackFile>;
fn resolve(
    service: &PackService,
    job: &Job,
    pack: &mut PackDefinition,
    remote: &mut RemoteMap,
    skipped: &mut Vec<MissingPackMod>,
    issues: &mut Vec<ImportIssue>,
) -> Result<()> {
    let cache = service.http.recent();
    loop {
        job.phase(PackState::Inspecting, RESOLVE_PHASE);
        let mut errors = vec![];
        let mut missing = vec![];
        let pending: Vec<_> = pack
            .files
            .iter()
            .enumerate()
            .filter_map(|(index, file)| match &file.source {
                PackFileSource::Platform { reference }
                    if !remote.contains_key(&file.id)
                        && !skipped.iter().any(|m| m.id == file.id) =>
                {
                    Some((index, reference))
                }
                _ => None,
            })
            .collect();
        let resolved = parallel::map(
            &pending,
            service.http.workers(),
            &job.cancel,
            |&(index, reference)| {
                let result = cache
                    .and_then(|cache| cache.resolved(reference))
                    .map_or_else(|| service.online.pack_file(reference, &job.cancel), Ok);
                Ok((index, result))
            },
        )?;
        for (index, resolution) in resolved {
            let file = &mut pack.files[index];
            match resolution {
                Ok(resolution) => {
                    file.is_mod = resolution.kind == PackContentKind::Mod;
                    if let Some(info) = &resolution.file {
                        file.path = modpack::content_path(&format!(
                            "{}/{}",
                            resolution.kind.directory(),
                            info.filename
                        ))?;
                        file.size = Some(info.size);
                        remote.insert(file.id.clone(), resolution);
                    } else if let Some(reason) = resolution.unavailable {
                        let e: CommandError = reason.into();
                        if file.is_mod && planning::can_skip_mod_download(&e.code) {
                            missing.push(missing_mod(
                                file,
                                resolution.project_name,
                                &PackHashes::default(),
                                &e,
                            ));
                        } else {
                            errors.push(e);
                        }
                    }
                }
                Err(e) if e.retryable || matches!(e.code.as_str(), "forbidden" | "notFound") => {
                    errors.push(context(&file.id, e))
                }
                Err(e) => return Err(e),
            }
        }
        if errors.is_empty() && missing.is_empty() {
            return Ok(());
        }
        match handle_file_issues(job, issues, RESOLVE_PHASE, &missing, errors, vec![])? {
            PackDecision::Retry => {}
            PackDecision::Files { skip_ids, .. } => {
                skipped.extend(missing.into_iter().filter(|m| skip_ids.contains(&m.id)))
            }
            _ => return Err(error("invalidDecision", "无效的文件处理选择")),
        }
    }
}

fn acquire(
    service: &PackService,
    job: &Job,
    target: &ImportTarget,
    all: &[PackFile],
    remote: &RemoteMap,
    skipped: &mut Vec<MissingPackMod>,
    issues: &mut Vec<ImportIssue>,
) -> Result<()> {
    let http = &service.http;
    let files: Vec<_> = all
        .iter()
        .filter(|f| !matches!(f.source, PackFileSource::Embedded { .. }))
        .collect();
    let mut done = BTreeSet::new();
    let mut replacements = BTreeMap::<String, PathBuf>::new();
    let library_matches = library_candidates(service)?;
    let instance = target.instance();
    loop {
        job.phase(PackState::Acquiring, ACQUIRE_PHASE);
        job.files(done.len(), files.len());
        let mut errors = vec![];
        let mut missing = vec![];
        let mut replaceable = vec![];
        let mut pending: Vec<_> = files
            .iter()
            .copied()
            .filter(|f| !done.contains(&f.id))
            .map(|f| (f, replacements.remove(&f.id)))
            .collect();
        pending.sort_by_cached_key(|(file, replacement)| {
            let local = replacement.is_some()
                || proof(file, remote).is_ok_and(|(hashes, key)| {
                    library_matches.contains_key(&key)
                        || http
                            .recent()
                            .is_some_and(|cache| cache.has_candidate(&hashes))
                });
            (local, std::cmp::Reverse(file.size.unwrap_or(0)))
        });
        let budget = http.mod_budget(pending.len());
        let sources = service.online.download_sources();
        let results = parallel::map(
            &pending,
            http.workers(),
            &job.cancel,
            |(file, replacement)| {
                let file = *file;
                let mod_budget = file
                    .is_mod
                    .then(|| super::transfer::ModTransfer::new(&budget));
                let (hashes, key) = proof(file, remote)?;
                let _parents = files::mkdir_parents(&instance, &file.path)?;
                let output = files::child(&instance, &file.path)?;
                let local = replacement.as_ref().or_else(|| {
                    library_matches.get(&key).filter(|path| {
                        path.is_file()
                            && files::verify(path, &hashes, file.size, &job.cancel).is_ok()
                    })
                });
                let result = if let Some(path) = local {
                    let copy = |target: &Path, progress: &mut dyn FnMut(u64, u64)| {
                        if file.is_mod {
                            super::transfer::copy(path, target, &hashes, file.size, &job.cancel)
                        } else {
                            files::copy(path, target, &hashes, &job.cancel, progress)
                        }
                    };
                    let result = match http.recent() {
                        Some(cache) => cache.obtain_content(
                            mod_budget.as_ref(),
                            (&hashes, file.size),
                            &output,
                            &job.cancel,
                            &mut |_, _| {},
                            copy,
                        ),
                        None => copy(&output, &mut |_, _| {}),
                    };
                    if result.is_ok() {
                        job.download_reused(&file.path);
                    }
                    result
                } else if let PackFileSource::Platform { reference } = &file.source {
                    http.obtain_for_import(
                        mod_budget.as_ref(),
                        (&hashes, file.size),
                        &file.path,
                        &output,
                        job,
                        |destination, progress| {
                            let resolution = &remote[&file.id];
                            if let Some(e) = &resolution.unavailable {
                                return Err(e.clone().into());
                            }
                            service.online.download_pack_file_with_budget(
                                reference,
                                resolution.file.as_ref().expect("已确认文件元数据"),
                                destination,
                                &job.cancel,
                                progress,
                                mod_budget.as_ref(),
                            )
                        },
                    )
                } else {
                    http.download_public(file, sources, &output, job, mod_budget.as_ref())
                };
                if result.is_ok() {
                    if let (Some(cache), Some(resolution)) = (http.recent(), remote.get(&file.id)) {
                        let _ = cache.remember_resolution(resolution);
                    }
                    job.file_completed();
                }
                budget.file_finished();
                Ok((file, hashes, result))
            },
        )?;
        for (file, hashes, result) in results {
            match result {
                Ok(()) => {
                    done.insert(file.id.clone());
                }
                Err(e) if e.code == "cancelled" => return Err(e),
                Err(e) => {
                    replaceable.push(file.id.clone());
                    if file.is_mod && planning::can_skip_mod_download(&e.code) {
                        missing.push(missing_mod(file, file.path.clone(), &hashes, &e));
                    } else {
                        errors.push(context(&file.path, e));
                    }
                }
            }
        }
        if done.len() == files.len() {
            return Ok(());
        }
        match handle_file_issues(job, issues, ACQUIRE_PHASE, &missing, errors, replaceable)? {
            PackDecision::Retry => {}
            PackDecision::Files {
                skip_ids,
                replacements: handles,
            } => {
                for item in missing.into_iter().filter(|m| skip_ids.contains(&m.id)) {
                    job.omit_download(&item.path);
                    done.insert(item.id.clone());
                    skipped.push(item);
                }
                for (id, handle) in handles {
                    replacements
                        .insert(id, service.selected_path(&handle, PackPicker::Replacement)?);
                }
            }
            _ => return Err(error("invalidDecision", "无效的文件处理选择")),
        }
    }
}

fn library_candidates(service: &PackService) -> Result<BTreeMap<String, PathBuf>> {
    let catalog = service.library.catalog_snapshot()?;
    let store = OnlineStore::open(&service.library.data_paths())?;
    let digest_keys = catalog
        .files
        .iter()
        .map(|f| format!("digest:{}", f.sha256))
        .collect::<Vec<_>>();
    let fingerprints = catalog
        .files
        .iter()
        .map(|f| format!("fingerprint-v1:{}", f.sha256))
        .collect::<Vec<_>>();
    let digest = store.get_many::<String>(&digest_keys)?;
    let fp = store.get_many::<crate::application::file_fingerprint::Fingerprint>(&fingerprints)?;
    let mut result = BTreeMap::new();
    for file in &catalog.files {
        if file.missing {
            continue;
        }
        let sha512 = digest.get(&format!("digest:{}", file.sha256));
        let sha1 = fp.get(&format!("fingerprint-v1:{}", file.sha256));
        if sha512.is_none() && sha1.is_none() {
            continue;
        }
        if let Ok(path) = service.library.resolve_library_file(&catalog, &file.id) {
            if let Some(hash) = sha512 {
                result.insert(format!("sha512-{hash}"), path.clone());
            }
            if let Some(fp) = sha1 {
                result.insert(format!("sha1-{}", fp.sha1), path);
            }
        }
    }
    Ok(result)
}
fn proof(file: &PackFile, remote: &RemoteMap) -> Result<(PackHashes, String)> {
    match &file.source {
        PackFileSource::Public { hashes, .. } => Ok((
            hashes.clone(),
            format!(
                "sha512-{}",
                hashes
                    .sha512
                    .as_ref()
                    .ok_or_else(|| error("integrity", "缺少 SHA-512"))?
            ),
        )),
        PackFileSource::Platform { .. } => {
            let h = remote
                .get(&file.id)
                .and_then(|resolution| resolution.file.as_ref())
                .ok_or_else(|| error("stalePlan", "缺少固定文件元数据"))?
                .digest()
                .value
                .to_lowercase();
            Ok((
                PackHashes {
                    sha1: Some(h.clone()),
                    ..Default::default()
                },
                format!("sha1-{h}"),
            ))
        }
        _ => Err(error("invalidEntry", "内嵌文件无需下载")),
    }
}
fn missing_mod(
    f: &PackFile,
    name: String,
    hashes: &PackHashes,
    e: &CommandError,
) -> MissingPackMod {
    MissingPackMod {
        id: f.id.clone(),
        name,
        version: None,
        reference: if let PackFileSource::Platform { reference } = &f.source {
            Some(reference.clone())
        } else {
            None
        },
        path: f.path.clone(),
        hashes: hashes.clone(),
        required: f.required,
        reason_code: if e.code == "notFound" {
            "fileNotFound".into()
        } else {
            e.code.clone()
        },
        reason: e.message.clone(),
    }
}
fn context(id: &str, mut e: CommandError) -> CommandError {
    e.message = format!("{id} · {}", e.message);
    e
}
fn handle_environment_issue(
    job: &Job,
    issues: &mut Vec<ImportIssue>,
    issue: &CommandError,
    part: &Part,
    mut repair: Option<RepairOffer>,
    target: &ImportTarget,
    http: &PackHttp,
) -> Result<bool> {
    let phase = job.phase_name();
    let mut displayed = issue.clone();
    let path = part.path().map(str::to_owned);
    let (skip, action, detail) = loop {
        match job.ask(PackQuestion::Environment {
            issue: displayed.clone(),
            repairable: repair.is_some(),
        })? {
            PackDecision::Retry => break (false, "重试", issue.message.clone()),
            PackDecision::SkipEnvironment => {
                break (true, "跳过受影响的环境安装", issue.message.clone());
            }
            PackDecision::RepairEnvironment if let Some(offer) = &repair => {
                job.phase(PackState::Installing, "修复共享环境文件");
                match target.repair_environment(offer, http, job) {
                    Ok(Some(backup)) => {
                        break (
                            false,
                            "已修复",
                            format!("{}。原文件已备份到 {}。", issue.message, backup.display()),
                        );
                    }
                    Ok(None) => {
                        break (
                            false,
                            "重新检查",
                            format!("{}。原冲突已解除，重新安装环境。", issue.message),
                        );
                    }
                    Err(failure)
                        if failure.code == "cancelled" || !failure.residuals.is_empty() =>
                    {
                        return Err(failure);
                    }
                    Err(failure) => {
                        displayed.message =
                            format!("{}\n修复失败。{}", issue.message, failure.message);
                        ImportIssue {
                            phase: "修复共享环境文件".into(),
                            path: path.clone(),
                            code: failure.code.clone(),
                            detail: failure.message,
                            possible_consequences: part.impact(),
                            action: "修复失败",
                        }
                        .record(issues);
                        if matches!(failure.code.as_str(), "sourceChanged" | "stalePlan") {
                            repair = None;
                        }
                    }
                }
            }
            _ => return Err(error("invalidDecision", "无效的环境安装选择")),
        }
    };
    ImportIssue {
        phase,
        path,
        code: issue.code.clone(),
        detail,
        possible_consequences: part.impact(),
        action,
    }
    .record(issues);
    Ok(skip)
}

fn handle_file_issues(
    job: &Job,
    issues: &mut Vec<ImportIssue>,
    phase: &str,
    missing: &[MissingPackMod],
    errors: Vec<CommandError>,
    replaceable_ids: Vec<String>,
) -> Result<PackDecision> {
    let decision = job.ask(PackQuestion::Files {
        missing: missing.to_vec(),
        errors: errors.clone(),
        replaceable_ids,
    })?;
    for failure in errors {
        ImportIssue {
            phase: phase.into(),
            path: None,
            code: failure.code,
            detail: failure.message,
            possible_consequences: "文件未补齐时，导入无法完成。",
            action: "继续处理",
        }
        .record(issues);
    }
    for file in missing {
        let action = match &decision {
            PackDecision::Files { skip_ids, .. } if skip_ids.contains(&file.id) => "跳过文件",
            PackDecision::Files { replacements, .. } if replacements.contains_key(&file.id) => {
                "使用本地文件"
            }
            _ => "重试",
        };
        ImportIssue {
            phase: phase.into(),
            path: Some(file.path.clone()),
            code: file.reason_code.clone(),
            detail: file.reason.clone(),
            possible_consequences: if file.required {
                "缺少必需模组可能导致启动失败，依赖该模组的功能可能不可用。"
            } else {
                "缺少此模组可能影响它提供的功能。"
            },
            action,
        }
        .record(issues);
    }
    Ok(decision)
}
fn can_skip_environment(issue: &CommandError) -> bool {
    issue.residuals.is_empty()
        && (issue.retryable
            || matches!(
                issue.code.as_str(),
                "sharedResourceConflict"
                    | "environmentConflict"
                    | "unsupportedEnvironment"
                    | "invalidMetadata"
                    | "invalidData"
                    | "integrity"
                    | "runtimeUnavailable"
                    | "runtimeConflict"
                    | "unavailable"
                    | "javaMismatch"
                    | "processTimeout"
            ))
}
#[cfg(windows)]
fn windows_version() -> Result<String> {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    if unsafe { RtlGetVersion(&mut info) } != 0 {
        return Err(error("unsupportedEnvironment", "无法识别当前 Windows 版本"));
    }
    Ok(format!(
        "{}.{}.{}",
        info.dwMajorVersion, info.dwMinorVersion, info.dwBuildNumber
    ))
}
#[cfg(not(windows))]
fn windows_version() -> Result<String> {
    Err(error(
        "unsupportedEnvironment",
        "整合包安装仅支持 Windows x64",
    ))
}
