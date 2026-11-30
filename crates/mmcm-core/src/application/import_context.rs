//! 同一导入计划共享判重索引和文件索引连接。
use super::*;
pub(super) struct ImportContext {
    pub(super) hashes: BTreeMap<String, BTreeSet<usize>>,
    pub(super) versions: BTreeMap<String, BTreeSet<usize>>,
    keys: Vec<(String, Option<String>)>,
    pub(super) files: Option<FileIndex>,
    pub(super) information: Option<OnlineStore>,
}
impl ImportContext {
    pub(super) fn new(catalog: &LibraryCatalog, paths: &PortablePaths) -> Self {
        let mut context = Self {
            hashes: BTreeMap::new(),
            versions: BTreeMap::new(),
            keys: vec![],
            files: FileIndex::open(paths.data_root()),
            information: OnlineStore::open(paths).ok(),
        };
        for (index, file) in catalog.files.iter().enumerate() {
            context.update(index, file);
        }
        context
    }
    pub(super) fn update(&mut self, index: usize, file: &LibraryFile) {
        if let Some((hash, key)) = self.keys.get(index) {
            if let Some(items) = self.hashes.get_mut(hash) {
                items.remove(&index);
            }
            if let Some(items) = key.as_ref().and_then(|k| self.versions.get_mut(k)) {
                items.remove(&index);
            }
        }
        let key = version_key(&file.mods);
        self.hashes
            .entry(file.sha256.clone())
            .or_default()
            .insert(index);
        if let Some(key) = &key {
            self.versions.entry(key.clone()).or_default().insert(index);
        }
        if index == self.keys.len() {
            self.keys.push((file.sha256.clone(), key));
        } else {
            self.keys[index] = (file.sha256.clone(), key);
        }
    }
}
