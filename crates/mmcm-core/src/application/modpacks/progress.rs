//! 导入过程中已知下载项的总字节与正在处理的文件。
use crate::domain::PackDownloadProgress;
use std::collections::{BTreeSet, HashMap, HashSet};

struct FileProgress {
    expected: Option<u64>,
    done: u64,
    received: bool,
}

#[derive(Default)]
pub(super) struct Downloads {
    files: HashMap<String, FileProgress>,
    local: HashSet<String>,
    active: BTreeSet<String>,
    total: u64,
    done: u64,
    unknown: usize,
    pub visible: bool,
}

impl Downloads {
    pub fn plan(&mut self, path: &str, size: Option<u64>) {
        if !self.local.contains(path) && !self.files.contains_key(path) {
            self.files.insert(
                path.to_owned(),
                FileProgress {
                    expected: size,
                    done: 0,
                    received: false,
                },
            );
            self.total += size.unwrap_or(0);
            self.unknown += usize::from(size.is_none());
        }
    }

    pub fn start(&mut self, path: &str, size: Option<u64>) {
        self.local.remove(path);
        self.plan(path, size);
        self.active.insert(path.to_owned());
        self.visible = true;
    }

    pub fn update(&mut self, path: &str, bytes: u64, size: Option<u64>) {
        let Some(file) = self.files.get_mut(path) else {
            return;
        };
        if file.expected.is_none()
            && let Some(size) = size
        {
            file.expected = Some(size);
            self.total += size;
            self.unknown -= 1;
        }
        let bytes = file.expected.map_or(bytes, |n| bytes.min(n));
        self.done = self.done - file.done + bytes;
        file.done = bytes;
    }

    pub fn finish(&mut self, path: &str, size: Option<u64>) {
        self.active.remove(path);
        if let Some(size) = size {
            self.update(path, size, Some(size));
            if let Some(file) = self.files.get_mut(path) {
                file.received = true;
            }
        } else {
            self.update(path, 0, None);
        }
    }

    pub fn reuse(&mut self, path: &str) {
        if !self.files.get(path).is_some_and(|file| file.received) {
            self.omit(path);
            self.local.insert(path.to_owned());
        }
    }

    pub fn omit(&mut self, path: &str) {
        self.active.remove(path);
        if let Some(file) = self.files.remove(path) {
            self.total -= file.expected.unwrap_or(0);
            self.unknown -= usize::from(file.expected.is_none());
            self.done -= file.done;
        }
    }

    pub fn snapshot(&self) -> Option<PackDownloadProgress> {
        self.visible.then(|| PackDownloadProgress {
            active_files: self.active.iter().cloned().collect(),
            done_bytes: self.done,
            total_bytes: (self.unknown == 0).then_some(self.total),
        })
    }
}
