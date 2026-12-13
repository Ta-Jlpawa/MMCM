//! 实例读取及索引复用；业务调用方不访问缓存容器。
use super::{
    binary_files,
    library_error::{Result, display, rule},
    library_index::{self, FileIndex},
    scan,
};
use crate::storage::diagnostics as perf;
use crate::{
    adapters::mod_metadata,
    domain::*,
    storage::{GameDirectory, PortablePaths, platform},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicBool},
};
#[derive(Clone)]
pub(crate) struct InstanceReader {
    paths: PortablePaths,
    caches: Arc<Mutex<InstanceCaches>>,
}
#[derive(Default)]
struct InstanceCaches {
    files: HashMap<String, HashMap<PathBuf, CachedInstanceFile>>,
    recent: Vec<String>,
}
impl InstanceReader {
    pub fn new(paths: PortablePaths) -> Self {
        Self {
            paths,
            caches: Arc::default(),
        }
    }
    pub fn read(&self, instance: &ManagedInstance, refresh: bool) -> Result<Vec<InstanceFile>> {
        let inventory = instance_paths(instance)?;
        self.read_inventory(instance, refresh, &inventory)
    }
    pub(crate) fn read_inventory(
        &self,
        instance: &ManagedInstance,
        refresh: bool,
        inventory: &InstancePaths,
    ) -> Result<Vec<InstanceFile>> {
        let id = &instance.id;
        let mut index = FileIndex::open(self.paths.data_root());
        let mut caches = self
            .caches
            .lock()
            .map_err(|_| rule(ui_text!("errors.instanceCacheUnavailable")))?;
        // 未变文件复用持久化索引，实际修改对象在事务中独立校验。
        if caches.files.len() >= 4 && !caches.files.contains_key(id) {
            let oldest = caches.recent.remove(0);
            caches.files.remove(&oldest);
        }
        caches.recent.retain(|current| current != id);
        caches.recent.push(id.clone());
        let cache = caches.files.entry(id.to_owned()).or_default();
        if refresh {
            cache.clear();
        }
        let files = scan_instance_cached(inventory, Some(cache), index.as_mut(), refresh)?;
        Ok(files)
    }
    pub fn cached_sources(&self, hashes: &BTreeSet<String>) -> Result<HashMap<String, PathBuf>> {
        let caches = self
            .caches
            .lock()
            .map_err(|_| rule(ui_text!("errors.instanceCacheUnavailable")))?;
        Ok(caches
            .files
            .values()
            .flat_map(|c| c.iter())
            .filter(|(_, f)| hashes.contains(&f.file.sha256))
            .map(|(p, f)| (f.file.sha256.clone(), p.clone()))
            .collect())
    }
}
struct CachedInstanceFile {
    size: u64,
    modified: std::time::SystemTime,
    created: Option<std::time::SystemTime>,
    file: InstanceFile,
}
pub(crate) fn read_jar(path: &Path) -> Result<(String, Vec<ModDeclaration>, Vec<String>)> {
    let file = scan::open_read(path)?;
    if file.metadata()?.len() > binary_files::MAX_JAR_BYTES {
        return Err(rule(ui_text!("errors.jarExceedsReadLimit")));
    }
    let (hash, _) = binary_files::hash_file(path)?;
    let (mods, issues) = mod_metadata::read_direct(file, &hash, &AtomicBool::new(false));
    Ok((hash, mods, issues))
}
pub(crate) fn managed_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.ends_with(".jar") || name.ends_with(".jar.disabled")
}
// 只枚举受管理路径，列表计数不读取 JAR 内容。
pub(crate) struct InstancePaths {
    pub(crate) files: Vec<(PathBuf, bool)>,
    metadata: BTreeMap<PathBuf, fs::Metadata>,
    _guards: Vec<fs::File>,
}
pub(crate) fn instance_paths(instance: &ManagedInstance) -> Result<InstancePaths> {
    perf::count(&perf::INVENTORIES, 1);
    let mut inventory = InstancePaths {
        files: vec![],
        metadata: BTreeMap::new(),
        _guards: vec![],
    };
    if !Path::new(&instance.mods_directory).try_exists()? {
        return Ok(inventory);
    }
    let root = GameDirectory::open(Path::new(&instance.mods_directory))?;
    let mut directories = vec![root.path().to_owned()];
    let old_disabled = Path::new(&instance.directory).join(".mmcm-disabled");
    if old_disabled.is_dir() {
        directories.push(old_disabled);
    }
    for directory in directories {
        inventory
            ._guards
            .push(platform::directory_guard(&directory)?);
        for e in fs::read_dir(&directory)? {
            let e = e?;
            let name = e.file_name().to_string_lossy().to_string();
            if !managed_name(&name) {
                continue;
            }
            if inventory.files.len() >= 10000 {
                return Err(rule(ui_text!("errors.instanceModsExceedScanLimit")));
            }
            let metadata = fs::symlink_metadata(e.path())?;
            if !metadata.is_file() || metadata.file_type().is_symlink() {
                return Err(rule(ui_text!("errors.modPathIsNotARegularFile")));
            }
            inventory.files.push((
                e.path(),
                directory == root.path() && !name.ends_with(".disabled"),
            ));
            inventory.metadata.insert(e.path(), metadata);
        }
    }
    Ok(inventory)
}
fn scan_instance_cached(
    inventory: &InstancePaths,
    mut cache: Option<&mut HashMap<PathBuf, CachedInstanceFile>>,
    mut index: Option<&mut FileIndex>,
    refresh: bool,
) -> Result<Vec<InstanceFile>> {
    let paths = &inventory.files;
    let mut files = Vec::with_capacity(paths.len());
    for (path, enabled) in paths {
        let metadata = &inventory.metadata[path];
        let modified = metadata.modified()?;
        let created = metadata.created().ok();
        if let Some(entry) = cache.as_ref().and_then(|c| c.get(path))
            && entry.size == metadata.len()
            && entry.modified == modified
            && entry.created == created
        {
            let mut file = entry.file.clone();
            crate::storage::diagnostics::memory_hit();
            file.enabled = *enabled;
            files.push(file);
            continue;
        }
        let (sha256, mods, issues) = read_indexed_stamp(
            path,
            index.as_deref_mut(),
            refresh,
            library_index::stamp_metadata(metadata)?,
        )?;
        let file = InstanceFile {
            path: display(path),
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .trim_end_matches(".disabled")
                .to_owned(),
            sha256,
            enabled: *enabled,
            mods,
            issues,
        };
        if let Some(cache) = cache.as_mut() {
            cache.insert(
                path.clone(),
                CachedInstanceFile {
                    size: metadata.len(),
                    modified,
                    created,
                    file: file.clone(),
                },
            );
        }
        files.push(file);
    }
    if let Some(cache) = cache {
        cache.retain(|path, _| inventory.metadata.contains_key(path));
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}
pub(crate) fn read_indexed(
    path: &Path,
    index: Option<&mut FileIndex>,
    refresh: bool,
) -> Result<library_index::Metadata> {
    let stamp = library_index::stamp(path)?;
    read_indexed_stamp(path, index, refresh, stamp)
}
fn read_indexed_stamp(
    path: &Path,
    mut index: Option<&mut FileIndex>,
    refresh: bool,
    stamp: String,
) -> Result<library_index::Metadata> {
    if !refresh && let Some(value) = index.as_ref().and_then(|index| index.get(path, &stamp)) {
        return Ok(value);
    }
    let value = read_jar(path)?;
    if let Some(index) = index.as_mut() {
        index.put(path, stamp, value.clone());
    }
    Ok(value)
}
pub(crate) fn inventory_stamp(instance: &ManagedInstance) -> Result<String> {
    let inventory = instance_paths(instance)?;
    inventory_fingerprint(&inventory)
}
pub(crate) fn inventory_fingerprint(inventory: &InstancePaths) -> Result<String> {
    let mut stamps = Vec::with_capacity(inventory.files.len());
    for (path, enabled) in &inventory.files {
        stamps.push((
            display(path),
            *enabled,
            library_index::stamp_metadata(&inventory.metadata[path])?,
        ));
    }
    stamps.sort();
    Ok(serde_json::to_string(&stamps)?)
}

pub(crate) fn target_identity(target: &ManagedInstance) -> Result<String> {
    let game = GameDirectory::open(Path::new(&target.directory))?;
    let mods = Path::new(&target.mods_directory);
    let mods_id = if mods.exists() {
        GameDirectory::open(mods)?.identity
    } else {
        String::new()
    };
    Ok(format!("{}:{mods_id}", game.identity))
}
