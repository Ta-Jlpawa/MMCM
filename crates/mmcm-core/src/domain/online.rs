use super::UiMessage;
use super::{InstanceEnvironment, LibraryOutcome, LibraryPreview, ModDeclaration};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS,
)]
#[serde(rename_all = "lowercase")]
pub enum ModPlatform {
    #[default]
    Modrinth,
    Curseforge,
}
impl ModPlatform {
    pub fn key(self) -> &'static str {
        match self {
            Self::Modrinth => "modrinth",
            Self::Curseforge => "curseforge",
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRef {
    pub platform: ModPlatform,
    pub project_id: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileRef {
    pub platform: ModPlatform,
    pub project_id: String,
    pub file_id: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SourcePolicy {
    #[default]
    Auto,
    Platform {
        platform: ModPlatform,
        project_id: Option<String>,
        file_id: Option<String>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum ChecksumAlgorithm {
    Sha512,
    Sha1,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct FileChecksum {
    pub algorithm: ChecksumAlgorithm,
    pub value: String,
}
impl FileChecksum {
    pub fn valid(&self) -> bool {
        self.value.len()
            == match self.algorithm {
                ChecksumAlgorithm::Sha512 => 128,
                ChecksumAlgorithm::Sha1 => 40,
            }
            && self
                .value
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PlatformSettingsStatus {
    pub configured: bool,
    pub busy: bool,
    pub state: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DownloadSource {
    Mcim,
    Modrinth,
    Curseforge,
}
impl DownloadSource {
    pub const DEFAULT_ORDER: [Self; 3] = [Self::Mcim, Self::Modrinth, Self::Curseforge];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mcim => ui_text!("backend.mcimCommunity"),
            Self::Modrinth => ui_text!("backend.modrinthOfficial"),
            Self::Curseforge => ui_text!("backend.curseforgeOfficial"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadSources {
    pub modrinth: bool,
    pub mcim: bool,
    pub curseforge: bool,
    pub priority: [DownloadSource; 3],
}
impl Default for DownloadSources {
    fn default() -> Self {
        Self {
            modrinth: true,
            mcim: true,
            curseforge: false,
            priority: DownloadSource::DEFAULT_ORDER,
        }
    }
}
impl DownloadSources {
    pub fn valid_order(self) -> bool {
        DownloadSource::DEFAULT_ORDER
            .iter()
            .all(|source| self.priority.contains(source))
    }
    pub fn ordered_for(self, platform: ModPlatform) -> impl Iterator<Item = DownloadSource> {
        self.priority
            .into_iter()
            .filter(move |source| match source {
                DownloadSource::Mcim => self.mcim,
                DownloadSource::Modrinth => self.modrinth && platform == ModPlatform::Modrinth,
                DownloadSource::Curseforge => {
                    self.curseforge && platform == ModPlatform::Curseforge
                }
            })
    }
    pub fn allows(self, platform: ModPlatform) -> bool {
        self.ordered_for(platform).next().is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineDependency {
    #[serde(default)]
    pub platform: ModPlatform,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub kind: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFile {
    pub filename: String,
    pub url: String,
    #[serde(default)]
    pub sha512: String,
    #[serde(default)]
    pub checksum: Option<FileChecksum>,
    #[ts(type = "number")]
    pub size: u64,
    pub primary: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemoteVersion {
    #[serde(default)]
    pub platform: ModPlatform,
    pub project_id: String,
    pub version_id: String,
    pub version: String,
    pub channel: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    pub dependencies: Vec<OnlineDependency>,
    pub files: Vec<RemoteFile>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineProject {
    #[serde(default)]
    pub platform: ModPlatform,
    pub id: String,
    pub title: String,
    pub description: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct FileOnlineInfo {
    #[serde(default)]
    pub platform: ModPlatform,
    pub sha256: String,
    pub project_id: Option<String>,
    #[serde(default)]
    pub project: Option<OnlineProject>,
    #[serde(default)]
    pub display: Option<ModInformation>,
    pub manual: bool,
    pub exact: Option<RemoteVersion>,
    #[ts(type = "number")]
    pub updated_at: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ModInformation {
    pub name: String,
    pub version: String,
    pub minecraft: Vec<String>,
    pub loaders: Vec<super::LoaderKind>,
    pub description: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineCandidate {
    #[serde(default)]
    pub platform: Option<ModPlatform>,
    pub id: String,
    pub name: String,
    pub version: String,
    pub channel: String,
    pub origin: String,
    pub comparable: bool,
    #[ts(type = "number")]
    pub bytes: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineItem {
    #[serde(default)]
    pub error: Option<super::CommandError>,
    pub id: String,
    pub name: String,
    pub sha256: String,
    pub mods: Vec<ModDeclaration>,
    pub enabled: bool,
    pub dependency: bool,
    pub status: super::OnlineItemState,
    pub message: String,
    pub info: Option<FileOnlineInfo>,
    pub projects: Vec<OnlineProject>,
    pub candidates: Vec<OnlineCandidate>,
    pub selected: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineTask {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub information_hashes: Vec<String>,
    pub id: String,
    pub revision: u32,
    pub kind: String,
    pub state: super::OnlineState,
    pub phase: String,
    pub target_name: Option<String>,
    pub environment: Option<InstanceEnvironment>,
    pub items: Vec<OnlineItem>,
    pub warnings: Vec<String>,
    pub processed: u32,
    pub total: u32,
    #[ts(type = "number")]
    pub downloaded: u64,
    #[ts(type = "number")]
    pub download_total: u64,
    pub downloads_completed: u32,
    pub downloads_total: u32,
    pub error: Option<super::CommandError>,
    pub preview: Option<LibraryPreview>,
    pub outcome: Option<LibraryOutcome>,
}
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OnlineProgress {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub id: String,
    pub revision: u32,
    pub state: super::OnlineState,
    pub phase: String,
    pub processed: u32,
    pub total: u32,
    #[ts(type = "number")]
    pub downloaded: u64,
    #[ts(type = "number")]
    pub download_total: u64,
    pub downloads_completed: u32,
    pub downloads_total: u32,
}
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum OnlineRequest {
    GroupAppend {
        target_id: String,
        group_id: String,
    },
    LibraryAppend {
        target_id: String,
        file_ids: Vec<String>,
    },
    Enrich {
        instance_id: Option<String>,
        files: Vec<String>,
        refresh: bool,
    },
    Copy {
        source_id: String,
        target_id: String,
        paths: Vec<String>,
    },
}
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum OnlineAction {
    Apply {
        mode: super::AppendStrategy,
    },
    Finish,
    Find,
    Search {
        platform: ModPlatform,
        item_id: String,
        query: String,
    },
    Bind {
        item_id: String,
        project: ProjectRef,
    },
    Unbind {
        item_id: String,
    },
    Source {
        item_id: String,
        source: SourcePolicy,
    },
    Choose {
        item_id: String,
        candidate_id: Option<String>,
    },
}

impl RemoteFile {
    pub fn digest(&self) -> FileChecksum {
        self.checksum.clone().unwrap_or(FileChecksum {
            algorithm: ChecksumAlgorithm::Sha512,
            value: self.sha512.clone(),
        })
    }
}
impl FileOnlineInfo {
    pub fn project_ref(&self) -> Option<ProjectRef> {
        self.project_id.as_ref().map(|id| ProjectRef {
            platform: self.platform,
            project_id: id.clone(),
        })
    }
}
impl RemoteVersion {
    pub fn reference(&self) -> FileRef {
        FileRef {
            platform: self.platform,
            project_id: self.project_id.clone(),
            file_id: self.version_id.clone(),
        }
    }
}
