//! 展示与筛选共用的持久化信息；仅从已读声明和联网缓存合成，不访问 JAR。
use super::compatibility_policy::minecraft_support;
use crate::domain::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct StoredInformation {
    pub(super) fingerprint: String,
    pub display: ModInformation,
    pub declarations: Vec<ModDeclaration>,
    exact: Option<RemoteVersion>,
}
impl StoredInformation {
    pub fn matches(&self, version: &str) -> bool {
        let info = FileOnlineInfo {
            platform: Default::default(),
            sha256: String::new(),
            project_id: None,
            project: None,
            display: None,
            manual: false,
            exact: self.exact.clone(),
            updated_at: 0,
        };
        minecraft_support(&self.declarations, version, Some(&info)) == Some(true)
    }
}
pub(super) fn compose_information(
    top: &[ModDeclaration],
    info: Option<&FileOnlineInfo>,
) -> StoredInformation {
    let exact = info.as_ref().and_then(|i| i.exact.clone());
    let project = info.as_ref().and_then(|i| i.project.as_ref());
    let unique = |values: Vec<String>| {
        let mut result = Vec::new();
        for value in values {
            if !value.is_empty() && !result.contains(&value) {
                result.push(value);
            }
        }
        result
    };
    let local_mc = unique(
        top.iter()
            .flat_map(|m| {
                m.dependencies
                    .iter()
                    .filter(|d| {
                        d.id == "minecraft" && matches!(d.kind.as_str(), "required" | "depends")
                    })
                    .map(|d| d.constraint.clone())
            })
            .collect(),
    );
    let loaders = exact
        .as_ref()
        .map(|v| {
            v.loaders
                .iter()
                .filter_map(|l| match l.as_str() {
                    "fabric" => Some(LoaderKind::Fabric),
                    "forge" => Some(LoaderKind::Forge),
                    "neoforge" => Some(LoaderKind::NeoForge),
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| {
            let mut loaders = Vec::new();
            for m in top {
                if !loaders.contains(&m.loader) {
                    loaders.push(m.loader);
                }
            }
            loaders
        });
    let display = ModInformation {
        name: project
            .map(|p| p.title.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| top.first().map(|m| m.name.clone()))
            .unwrap_or_default(),
        version: exact
            .as_ref()
            .map(|v| v.version.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                unique(top.iter().filter_map(|m| m.version.clone()).collect()).join(" / ")
            }),
        minecraft: exact
            .as_ref()
            .map(|v| v.game_versions.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or(local_mc),
        loaders,
        description: project
            .map(|p| p.description.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                unique(top.iter().filter_map(|m| m.description.clone()).collect()).join("\n")
            }),
    };
    StoredInformation {
        fingerprint: String::new(),
        display,
        declarations: top.to_vec(),
        exact,
    }
}
