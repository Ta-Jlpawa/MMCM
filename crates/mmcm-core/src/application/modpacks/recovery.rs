//! 将一次忽略绑定到触发问题的环境文件或安装步骤。
use crate::domain::CommandError;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

#[derive(Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Part {
    Description,
    Java,
    #[default]
    Base,
    Loader,
    File(String),
}

impl Part {
    pub fn path(&self) -> Option<&str> {
        match self {
            Self::File(path) => Some(path),
            _ => None,
        }
    }

    pub fn impact(&self) -> &'static str {
        match self {
            Self::Java => {
                "使用相应版本的 Java 前，依赖 Java 的安装器可能无法运行，实例也可能无法启动。"
            }
            Self::Loader => "加载器环境补齐前，启动器可能无法加载此整合包的模组。",
            Self::File(path) if path.starts_with("assets/") => {
                "受影响的原版资源可能缺失，游戏音效、纹理或启动器的资源检查可能受影响。"
            }
            _ => "受影响的运行文件补齐前，启动器可能无法启动实例。",
        }
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    current: Mutex<Part>,
    failures: Mutex<BTreeMap<String, String>>,
    omitted: BTreeSet<Part>,
}

impl Recovery {
    pub fn stage(&self, part: Part) {
        *self.current.lock().unwrap() = part;
    }

    pub fn file_error(&self, path: &str, mut issue: CommandError) -> CommandError {
        if issue.code != "sharedResourceConflict" {
            issue.message = format!("{path} · {}", issue.message);
        }
        self.failures
            .lock()
            .unwrap()
            .insert(issue.message.clone(), path.to_owned());
        issue
    }

    pub fn take(&self, issue: &CommandError) -> Part {
        let mut failures = self.failures.lock().unwrap();
        let path = failures.remove(&issue.message);
        failures.clear();
        path.map_or_else(|| self.current.lock().unwrap().clone(), Part::File)
    }

    pub fn ignore(&mut self, part: Part) {
        self.omitted.insert(part);
    }

    pub fn skips(&self, part: &Part) -> bool {
        self.omitted.contains(part)
    }

    pub fn skips_file(&self, path: &str) -> bool {
        self.omitted.iter().any(|part| part.path() == Some(path))
    }

    pub fn incomplete(&self) -> bool {
        !self.omitted.is_empty()
    }
}
