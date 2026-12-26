//! 联网任务只准备文件，最终写入继续使用库的统一计划和失败回退。
use crate::adapters::modrinth::Modrinth;
use crate::application::library::{AppendPreparation, AppendSource as Source};
use crate::application::mod_provider::{ModProvider, cancelled};
use crate::application::online_store::now;
use crate::application::platform_sources::{PlatformSources, source_disabled};
use crate::application::{
    binary_files,
    file_access::{hash_if_exists, resolve_directory},
    instance_reader::{instance_paths, inventory_stamp, target_identity},
    library::LibraryService,
    library_error::{display, uid},
    library_index::{self, FileIndex},
    library_rules::*,
    online_store::OnlineStore,
    scan,
};
use crate::storage::diagnostics as perf;
use crate::{
    domain::*,
    storage::{GameDirectory, PortablePaths},
};
use rusqlite::OptionalExtension;
use sha2::{Digest, Sha256, Sha512};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};
use std::{
    io::{Read, Seek},
    sync::atomic::Ordering,
};
#[path = "online_resolve.rs"]
mod resolve;
#[path = "online_tasks.rs"]
mod tasks;
type OResult<T> = std::result::Result<T, CommandError>;
fn message(e: impl Into<CommandError>) -> CommandError {
    e.into()
}
#[derive(Clone)]
struct Candidate {
    public: OnlineCandidate,
    source: Option<Source>,
    remote: Option<(RemoteVersion, RemoteFile)>,
    support: Option<bool>,
}
#[derive(Clone)]
struct Row {
    public: OnlineItem,
    original: Option<Source>,
    options: BTreeMap<String, Candidate>,
    project: Option<ProjectRef>,
    pin: Option<String>,
    source_policy: SourcePolicy,
}
struct Draft {
    request: OnlineRequest,
    rows: Vec<Row>,
    target: Option<ManagedInstance>,
    source_environment: Option<InstanceEnvironment>,
    target_stamp: String,
    target_identity: String,
    source_identity: Option<String>,
    base_revision: u32,
    warnings: Vec<String>,
    blockers: Vec<String>,
    preview: Option<LibraryPreview>,
    prepared: BTreeMap<String, Source>,
    mode: AppendStrategy,
    allow_network: bool,
}
struct Job {
    view: Mutex<OnlineTask>,
    draft: Mutex<Option<Draft>>,
    cancel: AtomicBool,
    busy: AtomicBool,
    directory: PathBuf,
}
#[derive(Clone)]
pub struct OnlineService {
    library: LibraryService,
    paths: PortablePaths,
    provider: Arc<dyn ModProvider>,
    curseforge: Arc<dyn ModProvider>,
    download_sources: Arc<Mutex<DownloadSources>>,
    credentials: super::platform_credentials::PlatformCredentials,
    jobs: Arc<Mutex<BTreeMap<String, Arc<Job>>>>,
    declarations_rebuild: Arc<Mutex<()>>,
}
impl OnlineService {
    pub fn open(library: LibraryService) -> OResult<Self> {
        Self::with_modrinth(
            library,
            Arc::new(Modrinth::new()?),
            Arc::new(Modrinth::mirror()?),
        )
    }
    pub fn with_provider(library: LibraryService, provider: Arc<dyn ModProvider>) -> OResult<Self> {
        Self::with_modrinth(library, provider.clone(), provider)
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn with_modrinth_download_providers(
        library: LibraryService,
        provider: Arc<dyn ModProvider>,
        mirror: Arc<dyn ModProvider>,
    ) -> OResult<Self> {
        Self::with_modrinth(library, provider, mirror)
    }
    fn with_modrinth(
        library: LibraryService,
        provider: Arc<dyn ModProvider>,
        modrinth_mirror: Arc<dyn ModProvider>,
    ) -> OResult<Self> {
        let paths = library.data_paths();
        let credentials = super::platform_credentials::PlatformCredentials::open(&paths);
        let official = Arc::new(
            crate::adapters::curseforge::CurseForge::new(credentials.clone()).map_err(message)?,
        );
        let mirror = Arc::new(crate::adapters::curseforge::CurseForge::mirror().map_err(message)?);
        Self::assemble(
            library,
            provider,
            modrinth_mirror,
            official,
            mirror,
            credentials,
        )
    }
    pub fn with_providers(
        library: LibraryService,
        modrinth: Arc<dyn ModProvider>,
        curseforge: Arc<dyn ModProvider>,
    ) -> OResult<Self> {
        let mirror = Arc::new(crate::adapters::curseforge::CurseForge::mirror().map_err(message)?);
        let credentials =
            super::platform_credentials::PlatformCredentials::open(&library.data_paths());
        Self::assemble(
            library,
            modrinth.clone(),
            modrinth,
            curseforge,
            mirror,
            credentials,
        )
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn with_download_providers(
        library: LibraryService,
        modrinth: Arc<dyn ModProvider>,
        official: Arc<dyn ModProvider>,
        mirror: Arc<dyn ModProvider>,
    ) -> OResult<Self> {
        let credentials =
            super::platform_credentials::PlatformCredentials::open(&library.data_paths());
        Self::assemble(
            library,
            modrinth,
            Arc::new(Modrinth::mirror()?),
            official,
            mirror,
            credentials,
        )
    }
    fn assemble(
        library: LibraryService,
        modrinth: Arc<dyn ModProvider>,
        modrinth_mirror: Arc<dyn ModProvider>,
        official: Arc<dyn ModProvider>,
        mirror: Arc<dyn ModProvider>,
        credentials: super::platform_credentials::PlatformCredentials,
    ) -> OResult<Self> {
        let paths = library.data_paths();
        fs::create_dir_all(paths.data_root().join("online-staging"))?;
        let connection = rusqlite::Connection::open(paths.database())?;
        connection.busy_timeout(std::time::Duration::from_secs(3))?;
        let stored: Option<String> = connection
            .query_row(
                "SELECT value FROM app_metadata WHERE key='download-sources-v1'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let mut settings: DownloadSources = stored
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        if !settings.valid_order() {
            settings.priority = DownloadSource::DEFAULT_ORDER;
        }
        let download_sources = Arc::new(Mutex::new(settings));
        let sources = |platform, official: Arc<dyn ModProvider>, mirror| {
            let same_provider = Arc::ptr_eq(&official, &mirror);
            let official = Arc::new(super::remote_queries::SharedQueries::new(official));
            let mirror = if same_provider {
                official.clone()
            } else {
                Arc::new(super::remote_queries::SharedQueries::new(mirror))
            };
            Arc::new(PlatformSources {
                platform,
                settings: download_sources.clone(),
                official,
                mirror,
            })
        };
        let provider = sources(ModPlatform::Modrinth, modrinth, modrinth_mirror);
        let curseforge = sources(ModPlatform::Curseforge, official, mirror);
        Ok(Self {
            library,
            paths,
            credentials,
            download_sources,
            curseforge,
            provider,
            jobs: Arc::default(),
            declarations_rebuild: Arc::default(),
        })
    }
    pub fn download_sources(&self) -> DownloadSources {
        *self
            .download_sources
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }
    fn source_cache_scope(&self, platform: ModPlatform) -> u8 {
        self.download_sources()
            .ordered_for(platform)
            .fold(0, |key, source| {
                key * 3 + if source == DownloadSource::Mcim { 2 } else { 1 }
            })
    }
    pub fn save_download_sources(&self, settings: DownloadSources) -> OResult<DownloadSources> {
        if !settings.valid_order() {
            return Err(CommandError::new(
                "validation",
                ui_text!("errors.includeEachDownloadSourceExactlyOnce"),
            ));
        }
        let mut current = self.download_sources.lock().map_err(message)?;
        let connection = rusqlite::Connection::open(self.paths.database())?;
        connection.busy_timeout(std::time::Duration::from_secs(3))?;
        connection.execute(
            "INSERT INTO app_metadata(key,value) VALUES('download-sources-v1',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [serde_json::to_string(&settings)?],
        )?;
        *current = settings;
        Ok(settings)
    }
    fn provider_for(
        &self,
        platform: ModPlatform,
    ) -> super::mod_provider::RemoteResult<&dyn ModProvider> {
        if !self.download_sources().allows(platform) {
            return Err(source_disabled(platform));
        }
        Ok(match platform {
            ModPlatform::Modrinth => self.provider.as_ref(),
            ModPlatform::Curseforge => self.curseforge.as_ref(),
        })
    }
    pub(crate) fn modrinth_alternatives(
        &self,
        sha1: &str,
        cancel: &AtomicBool,
    ) -> OResult<Vec<RemoteVersion>> {
        self.provider_for(ModPlatform::Modrinth)?
            .identify(sha1, cancel)
            .map_err(message)
    }
    pub fn pack_file(
        &self,
        reference: &FileRef,
        cancel: &AtomicBool,
    ) -> OResult<super::mod_provider::FixedPackFile> {
        let result = self
            .provider_for(reference.platform)?
            .pack_file(reference, cancel)
            .map_err(message)?;
        Ok(result)
    }
    pub fn download_pack_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> OResult<()> {
        self.download_pack_file_with_budget(reference, file, target, cancel, progress, None)
    }
    pub(crate) fn download_pack_file_with_budget(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        budget: Option<&crate::application::modpacks::transfer::ModTransfer<'_>>,
    ) -> OResult<()> {
        self.provider_for(reference.platform)?
            .download_pack_file_with_budget(reference, file, target, cancel, progress, budget)
            .map_err(message)
    }
    pub fn download_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> OResult<()> {
        self.provider_for(reference.platform)?
            .download_file(reference, file, target, cancel, progress)
            .map_err(message)
    }
    pub fn platform_settings(&self) -> PlatformSettingsStatus {
        self.credentials.status()
    }
    pub fn save_platform_key(&self, key: Option<String>) -> OResult<PlatformSettingsStatus> {
        self.credentials.save(key).map_err(message)
    }
    pub fn validate_platform_key(&self) -> OResult<PlatformSettingsStatus> {
        crate::adapters::curseforge::CurseForge::new(self.credentials.clone())
            .map_err(message)?
            .validate()
            .map_err(message)
    }
    fn store(&self) -> OResult<OnlineStore> {
        Ok(OnlineStore::open(&self.paths)?)
    }
    pub fn information(
        &self,
        mut hashes: Vec<String>,
    ) -> OResult<BTreeMap<String, FileOnlineInfo>> {
        if hashes.len() > 500 || hashes.iter().any(|h| !valid_hash(h, 64)) {
            return Err(ui_text!("errors.invalidOnlineInformationRequest").into());
        }
        hashes.sort();
        hashes.dedup();
        let store = self.store()?;
        let stored = store.stored_information(&hashes)?;
        let missing: Vec<_> = hashes
            .iter()
            .filter(|hash| {
                !stored.contains_key(&format!("information-v2:{hash}"))
                    && !stored.contains_key(&format!("information-v1:{hash}"))
            })
            .map(|hash| format!("declarations-v1:{hash}"))
            .collect();
        let mut declarations = store.get_many::<Vec<ModDeclaration>>(&missing)?;
        if declarations.len() != missing.len() {
            // 冷缓存的多个 IPC 批次共用一次目录解析和声明索引重建。
            let _rebuild = self.declarations_rebuild.lock().map_err(message)?;
            declarations = store.get_many(&missing)?;
            if declarations.len() != missing.len() {
                let catalog = self.library.catalog_snapshot().map_err(message)?;
                let records: Vec<_> = catalog
                    .files
                    .iter()
                    .map(|file| (format!("declarations-v1:{}", file.sha256), &file.mods))
                    .collect();
                store.put_many(&records)?;
                declarations = store.get_many(&missing)?;
            }
        }
        let mut result = store.info_many(&hashes)?;
        // 同批展示与平台信息共用已读取的记录，仍逐项复核内容和人工关联。
        let requested = hashes.iter().map(|hash| {
            (
                hash.as_str(),
                declarations
                    .get(&format!("declarations-v1:{hash}"))
                    .map(Vec::as_slice),
            )
        });
        let mut display = store.resolve_information(requested, &result, stored)?;
        for hash in hashes {
            let info = result.entry(hash.clone()).or_insert(FileOnlineInfo {
                platform: Default::default(),
                sha256: hash.clone(),
                project_id: None,
                project: None,
                display: None,
                manual: false,
                exact: None,
                updated_at: 0,
            });
            info.display = display.remove(&hash).map(|v| v.display);
        }
        Ok(result)
    }
    fn selected_sources(
        &self,
        instance: Option<&str>,
        files: &[String],
        state: &LibraryCatalog,
        store: &OnlineStore,
    ) -> OResult<Vec<Source>> {
        if files.is_empty()
            || files.len() > 1000
            || files.iter().collect::<BTreeSet<_>>().len() != files.len()
        {
            return Err(ui_text!("errors.select1To1000DistinctFiles").into());
        }
        let mut selected = Vec::new();
        if let Some(id) = instance {
            let instance = find_instance(state, id).map_err(message)?;
            let index = FileIndex::open(self.paths.data_root())
                .ok_or(ui_text!("errors.modIndexUnavailableRefreshAndRetry"))?;
            for (path, enabled) in instance_paths(instance).map_err(message)?.files {
                if files.contains(&display(&path)) {
                    let stamp = library_index::stamp(&path).map_err(message)?;
                    let (sha256, mods, issues) = index
                        .get(&path, &stamp)
                        .ok_or(ui_text!("errors.instanceModsChangedRefreshAndRetry"))?;
                    selected.push(Source {
                        file: LibraryFile {
                            id: sha256.clone(),
                            name: path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .trim_end_matches(".disabled")
                                .into(),
                            sha256,
                            mods,
                            issues,
                            missing: false,
                        },
                        path,
                        enabled,
                    });
                }
            }
        } else {
            for id in files {
                let file = find_file(state, id).map_err(message)?;
                let path = self
                    .library
                    .resolve_library_file(state, id)
                    .map_err(message)?;
                selected.push(Source {
                    file: file.clone(),
                    path,
                    enabled: true,
                });
            }
        }
        if selected.len() != files.len() {
            return Err(ui_text!("errors.sourceFileChangedRefreshAndSelectAgain").into());
        }
        store.information_many(
            &selected
                .iter()
                .map(|s| (s.file.sha256.as_str(), s.file.mods.as_slice()))
                .collect::<Vec<_>>(),
        )?;
        Ok(selected)
    }
    fn exact_info(
        &self,
        source: &Source,
        refresh: bool,
        cancel: &AtomicBool,
        store: &OnlineStore,
    ) -> OResult<Option<FileOnlineInfo>> {
        if let Some(binding) = store.binding(&source.file.sha256) {
            return self.exact_info_on(source, binding.platform, refresh, cancel, store);
        }
        let settings = self.download_sources();
        let mut result = None;
        for platform in [ModPlatform::Modrinth, ModPlatform::Curseforge] {
            if settings.allows(platform) {
                result = self.exact_info_on(source, platform, refresh, cancel, store)?;
                if result.as_ref().is_some_and(|i| i.project_id.is_some()) {
                    break;
                }
            }
        }
        Ok(result)
    }
    fn exact_info_on(
        &self,
        source: &Source,
        platform: ModPlatform,
        refresh: bool,
        cancel: &AtomicBool,
        store: &OnlineStore,
    ) -> OResult<Option<FileOnlineInfo>> {
        self.content_info(
            &source.file.sha256,
            &source.path,
            platform,
            refresh,
            cancel,
            store,
        )
    }
    pub(crate) fn export_context(&self) -> OResult<PackInformation<'_>> {
        Ok(PackInformation {
            service: self,
            store: self.store()?,
        })
    }
    fn content_info(
        &self,
        hash: &str,
        path: &Path,
        platform: ModPlatform,
        refresh: bool,
        cancel: &AtomicBool,
        store: &OnlineStore,
    ) -> OResult<Option<FileOnlineInfo>> {
        let old = store.platform_info(hash, platform);
        let miss_key = format!(
            "source-miss:{}:{}:{hash}",
            platform.key(),
            self.source_cache_scope(platform)
        );
        if !refresh
            && old.as_ref().is_some_and(|i| {
                let age = now().saturating_sub(i.updated_at);
                if i.exact.is_some() {
                    age < 86400 || !self.download_sources().allows(platform)
                } else {
                    age < 900 && store.get::<bool>(&miss_key, Some(900)) == Some(true)
                }
            })
        {
            return Ok(old);
        }
        cancelled(cancel).map_err(message)?;
        self.provider_for(platform)?
            .ensure_available()
            .map_err(message)?;
        let mut fingerprint = None;
        let identifier = if platform == ModPlatform::Modrinth {
            let key = format!("digest:{}", hash);
            if let Some(hash) = store.get::<String>(&key, None) {
                hash
            } else {
                let (sha256, sha512) = hashes(path, cancel)?;
                if sha256 != hash {
                    return Err(ui_text!("errors.sourceContentsChangedSelectAgain").into());
                }
                store.put(&key, &sha512)?;
                sha512
            }
        } else {
            let value = cached_fingerprint(store, path, hash, cancel)?;
            let id = value.murmur2.to_string();
            fingerprint = Some(value);
            id
        };
        let matches = self
            .provider_for(platform)?
            .identify(&identifier, cancel)
            .map_err(message)?;
        let matches: Vec<_> = matches
            .into_iter()
            .filter(|v| v.platform == platform)
            .filter(|v| {
                v.files.iter().any(|f| {
                    if let Some(fp) = &fingerprint {
                        f.digest().algorithm == ChecksumAlgorithm::Sha1
                            && f.digest().value == fp.sha1
                            && f.size == fp.size
                    } else {
                        f.digest().algorithm == ChecksumAlgorithm::Sha512
                            && f.digest().value == identifier
                    }
                })
            })
            .filter(|v| {
                old.as_ref()
                    .filter(|i| i.manual)
                    .and_then(|i| i.project_id.as_ref())
                    .is_none_or(|id| *id == v.project_id)
            })
            .collect();
        let exact = if matches.len() == 1 {
            matches.into_iter().next()
        } else {
            None
        };
        if exact.is_none() && old.as_ref().is_some_and(|i| i.exact.is_some()) {
            return Ok(old);
        }
        let project_id = exact
            .as_ref()
            .map(|v| v.project_id.clone())
            .or_else(|| old.as_ref().and_then(|i| i.project_id.clone()));
        let info = FileOnlineInfo {
            platform,
            sha256: hash.to_owned(),
            display: None,
            project: project_id
                .as_ref()
                .and_then(|id| store.get(&project_key(platform, id), Some(86400))),
            project_id,
            manual: old.as_ref().is_some_and(|i| i.manual),
            exact,
            updated_at: now(),
        };
        store.put_info(&info)?;
        if info.exact.is_none() {
            store.put(&miss_key, &true)?;
        }
        Ok(Some(info))
    }
    fn project_info(
        &self,
        reference: &ProjectRef,
        cancel: &AtomicBool,
        store: &OnlineStore,
    ) -> Option<OnlineProject> {
        let key = project_key(reference.platform, &reference.project_id);
        if let Some(project) = store.get(&key, Some(86400)) {
            return Some(project);
        }
        match self
            .provider_for(reference.platform)
            .and_then(|provider| provider.project(&reference.project_id, cancel))
        {
            Ok(project) => {
                let _ = store.put(&key, &project);
                Some(project)
            }
            Err(_) => store.get(&key, None),
        }
    }
    fn prefetch_projects(
        &self,
        rows: &mut [Row],
        store: &OnlineStore,
        cancel: &AtomicBool,
    ) -> OResult<()> {
        for platform in [ModPlatform::Modrinth, ModPlatform::Curseforge] {
            let ids: BTreeSet<_> = rows
                .iter()
                .filter_map(|r| r.project.as_ref())
                .filter(|p| p.platform == platform)
                .map(|p| p.project_id.clone())
                .collect();
            let needed: Vec<_> = ids
                .into_iter()
                .filter(|id| {
                    store
                        .get::<OnlineProject>(&project_key(platform, id), Some(86400))
                        .is_none()
                })
                .collect();
            for batch in needed.chunks(50) {
                cancelled(cancel).map_err(message)?;
                match self
                    .provider_for(platform)
                    .and_then(|provider| provider.projects(batch, cancel))
                {
                    Ok(projects) => store.put_many(
                        &projects
                            .into_iter()
                            .filter(|p| p.platform == platform)
                            .map(|p| (project_key(platform, &p.id), p))
                            .collect::<Vec<_>>(),
                    )?,
                    Err(e) if e.code == "cancelled" => return Err(message(e)),
                    Err(_) => {}
                }
            }
        }
        for row in rows {
            if let Some(info) = row.public.info.as_mut()
                && let Some(reference) = info.project_ref()
                && let Some(project) = store.get::<OnlineProject>(
                    &project_key(reference.platform, &reference.project_id),
                    None,
                )
            {
                info.project = Some(project);
                store.put_info(info)?;
            }
        }
        Ok(())
    }
}
fn valid_hash(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn hashes(path: &Path, cancel: &AtomicBool) -> OResult<(String, String)> {
    let mut input = scan::open_read(path).map_err(message)?;
    hash_reader(&mut input, cancel).map(|(a, b, _)| (a, b))
}
fn hash_reader(input: &mut fs::File, cancel: &AtomicBool) -> OResult<(String, String, String)> {
    let mut c = sha1::Sha1::new();
    let mut a = Sha256::new();
    let mut b = Sha512::new();
    let mut buf = [0; 65536];
    loop {
        cancelled(cancel).map_err(message)?;
        let n = input.read(&mut buf).map_err(message)?;
        if n == 0 {
            break;
        }
        c.update(&buf[..n]);
        a.update(&buf[..n]);
        perf::count(&perf::HASH_BYTES, n as u64);
        b.update(&buf[..n]);
    }
    Ok((
        format!("{:x}", a.finalize()),
        format!("{:x}", b.finalize()),
        format!("{:x}", c.finalize()),
    ))
}
fn read_verified_download(
    path: &Path,
    expected: &FileChecksum,
    cancel: &AtomicBool,
) -> OResult<(String, Vec<ModDeclaration>, Vec<String>)> {
    let mut input = scan::open_read(path).map_err(message)?;
    if input.metadata().map_err(message)?.len() > binary_files::MAX_JAR_BYTES {
        return Err(CommandError::new(
            "restricted",
            ui_text!("errors.downloadExceedsReadLimit"),
        ));
    }
    let (hash, sha512, sha1) = hash_reader(&mut input, cancel)?;
    if !expected.valid()
        || (match expected.algorithm {
            ChecksumAlgorithm::Sha512 => sha512,
            ChecksumAlgorithm::Sha1 => sha1,
        }) != expected.value
    {
        return Err(CommandError::new(
            "checksum",
            ui_text!("errors.verificationFailedTargetUnchanged"),
        ));
    }
    input.rewind().map_err(message)?;
    let (mods, issues) = crate::adapters::mod_metadata::read_direct(input, &hash, cancel);
    cancelled(cancel).map_err(message)?;
    if mods.is_empty() {
        return Err(CommandError::new(
            "invalidData",
            ui_text!("errors.unrecognizedModJAR"),
        ));
    }
    Ok((hash, mods, issues))
}
fn loader_name(loader: LoaderKind) -> &'static str {
    match loader {
        LoaderKind::Fabric => "fabric",
        LoaderKind::Forge => "forge",
        LoaderKind::NeoForge => "neoforge",
        _ => "unknown",
    }
}
fn support(
    file: &LibraryFile,
    env: &InstanceEnvironment,
    info: Option<&FileOnlineInfo>,
) -> Option<bool> {
    env.minecraft_version.as_deref()?;
    if !env.loader.supports_mods() {
        return None;
    }
    crate::application::compatibility_policy::assess_environment(&file.mods, env, info).compatible
}
fn version_key_for_sort(raw: &str) -> Option<(Vec<u64>, semver::Prerelease)> {
    // 仅去掉明确的 MC 前缀和加载器后缀，保留模组预发布版本用于比较。
    let mut raw = raw.trim();
    if let Some((mc, version)) = raw.strip_prefix("mc").and_then(|s| s.split_once('-'))
        && !mc.is_empty()
        && mc
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
    {
        raw = version;
    }
    for suffix in ["-fabric", "-neoforge", "-forge"] {
        if let Some(version) = raw.strip_suffix(suffix) {
            raw = version;
            break;
        }
    }
    if let Some(version) = raw.strip_prefix('v')
        && version.starts_with(|c: char| c.is_ascii_digit())
    {
        raw = version;
    }
    if let Ok(v) = semver::Version::parse(raw) {
        return Some((vec![v.major, v.minor, v.patch], v.pre));
    }
    let mut numbers = raw
        .split('.')
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    if numbers.is_empty() || numbers.len() > 8 {
        return None;
    }
    while numbers.len() < 3 {
        numbers.push(0);
    }
    while numbers.len() > 3 && numbers.last() == Some(&0) {
        numbers.pop();
    }
    Some((numbers, semver::Prerelease::EMPTY))
}
fn declared_version(mods: &[ModDeclaration]) -> String {
    let all: Vec<_> = mods
        .iter()
        .filter(|m| m.nested_path.is_none())
        .map(|m| m.version.clone().unwrap_or_default())
        .collect();
    if all.is_empty() {
        return String::new();
    }
    if all.iter().all(|v| {
        version_key_for_sort(v).is_some()
            && version_key_for_sort(v) == version_key_for_sort(&all[0])
    }) {
        all[0].clone()
    } else {
        all.join(" / ")
    }
}
fn sort_candidates(candidates: &mut [Candidate]) {
    let channel = |s: &str| match s {
        "release" => 0,
        "beta" => 1,
        "alpha" => 2,
        _ => 3,
    };
    candidates.sort_by(|a, b| {
        let av = version_key_for_sort(&a.public.version);
        let bv = version_key_for_sort(&b.public.version);
        channel(&a.public.channel)
            .cmp(&channel(&b.public.channel))
            .then_with(|| bv.cmp(&av))
            .then_with(|| a.public.id.cmp(&b.public.id))
    });
}

fn project_key(platform: ModPlatform, id: &str) -> String {
    format!("project:{}:{id}", platform.key())
}

pub(crate) struct PackInformation<'a> {
    service: &'a OnlineService,
    store: OnlineStore,
}
fn cached_fingerprint(
    store: &OnlineStore,
    path: &Path,
    hash: &str,
    cancel: &AtomicBool,
) -> OResult<super::file_fingerprint::Fingerprint> {
    let key = format!("fingerprint-v1:{hash}");
    if let Some(value) = store.get(&key, None) {
        return Ok(value);
    }
    let value = super::file_fingerprint::read(path, hash, cancel).map_err(message)?;
    store.put(&key, &value)?;
    Ok(value)
}

impl PackInformation<'_> {
    pub(crate) fn cached_version(
        &self,
        hash: &str,
        platform: ModPlatform,
    ) -> Option<RemoteVersion> {
        self.store.platform_info(hash, platform)?.exact
    }
    pub(crate) fn saved_reference(&self, key: &str) -> Option<PackFileSource> {
        self.store.get(key, None)
    }
    pub(crate) fn remember(&self, sources: &[(String, PackFileSource)]) {
        // 引用缓存只是加速项，不能让已提交的导入失败。
        let _ = self.store.put_many(sources);
    }
    pub(crate) fn check_source(&self, platform: ModPlatform) -> OResult<()> {
        self.service.provider_for(platform)?;
        Ok(())
    }
    pub(crate) fn fingerprints(
        &self,
        keys: &[String],
    ) -> OResult<BTreeMap<String, super::file_fingerprint::Fingerprint>> {
        Ok(self.store.get_many(keys)?)
    }
    pub(crate) fn remember_fingerprints(
        &self,
        values: &[(String, super::file_fingerprint::Fingerprint)],
    ) {
        let _ = self.store.put_many(values);
    }
    pub(crate) fn candidates(
        &self,
        platform: ModPlatform,
        ids: &[String],
        cancel: &AtomicBool,
    ) -> OResult<Vec<RemoteVersion>> {
        let provider = self.service.provider_for(platform)?;
        if let [id] = ids {
            provider.identify(id, cancel).map_err(message)
        } else {
            provider.identify_pack(ids, cancel).map_err(message)
        }
    }
}
