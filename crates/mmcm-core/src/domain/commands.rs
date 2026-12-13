use super::UiMessage;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct CommandError {
    #[serde(default)]
    #[ts(optional)]
    pub ui: Option<UiMessage>,
    pub code: String,
    pub message: String,
    pub retryable: bool,
    pub residuals: Vec<String>,
}
impl CommandError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        let message = message.into();
        Self {
            ui: UiMessage::describe(&message),
            code: code.into(),
            message,
            retryable: matches!(
                code,
                "busy"
                    | "network"
                    | "rateLimited"
                    | "download"
                    | "downloadInterrupted"
                    | "retryLater"
                    | "missingApiKey"
                    | "invalidApiKey"
                    | "credentialUnreadable"
                    | "sourceDisabled"
                    | "sourcesUnavailable"
            ),
            residuals: vec![],
        }
    }
    pub fn internal(error: impl std::fmt::Display) -> Self {
        Self::new("internal", error.to_string())
    }
}
impl From<String> for CommandError {
    fn from(message: String) -> Self {
        Self::new("validation", message)
    }
}
impl From<&str> for CommandError {
    fn from(message: &str) -> Self {
        Self::new("validation", message)
    }
}
impl From<std::io::Error> for CommandError {
    fn from(error: std::io::Error) -> Self {
        if matches!(error.raw_os_error(), Some(32 | 33)) {
            return Self::new("busy", error.to_string());
        }
        if matches!(error.raw_os_error(), Some(112 | 39)) {
            return Self::new("insufficientSpace", error.to_string());
        }
        let code = match error.kind() {
            std::io::ErrorKind::WouldBlock => "busy",
            std::io::ErrorKind::PermissionDenied => "accessDenied",
            std::io::ErrorKind::NotFound => "notFound",
            _ => "io",
        };
        Self::new(code, error.to_string())
    }
}

impl OnlineState {
    pub fn transition(self, next: Self) -> Result<Self, CommandError> {
        if matches!(
            (self, next),
            (Self::Review | Self::Failed, Self::Running)
                | (
                    Self::Running,
                    Self::Review | Self::Completed | Self::Cancelled | Self::Failed
                )
        ) {
            Ok(next)
        } else {
            Err(CommandError::new(
                "invalidState",
                ui_text!("errors.operationChangedWaitForLatestResult"),
            ))
        }
    }
}
impl From<rusqlite::Error> for CommandError {
    fn from(error: rusqlite::Error) -> Self {
        let code = if matches!(
            error.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ) {
            "busy"
        } else {
            "database"
        };
        Self::new(code, error.to_string())
    }
}
impl From<serde_json::Error> for CommandError {
    fn from(error: serde_json::Error) -> Self {
        Self::new("invalidData", error.to_string())
    }
}
impl<T> From<std::sync::PoisonError<T>> for CommandError {
    fn from(_: std::sync::PoisonError<T>) -> Self {
        Self::new("internal", ui_text!("errors.operationLockUnavailable"))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OperationNotice {
    pub code: String,
    pub target: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ChangeScope {
    #[serde(default)]
    pub group_ids: Vec<String>,
    #[serde(default)]
    pub information_hashes: Vec<String>,
    #[serde(default)]
    pub locations_changed: bool,
    #[serde(default)]
    pub directories_changed: bool,
    pub revision: Option<u32>,
    pub instance_ids: Vec<String>,
    pub instance_files_changed: bool,
    pub file_ids: Vec<String>,
    pub catalog: bool,
    pub conservative: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ApplyMode {
    Append,
    Switch,
}
impl ApplyMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::Switch => "switch",
        }
    }
}
impl std::ops::Deref for ApplyMode {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl PartialEq<&str> for ApplyMode {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::fmt::Display for ApplyMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum InstanceActionKind {
    Enable,
    Disable,
    Copy,
    Import,
    Group,
    Remove,
}
impl InstanceActionKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Enable => "enable",
            Self::Disable => "disable",
            Self::Copy => "copy",
            Self::Import => "import",
            Self::Group => "group",
            Self::Remove => "remove",
        }
    }
}
impl std::ops::Deref for InstanceActionKind {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl PartialEq<&str> for InstanceActionKind {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::fmt::Display for InstanceActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum AppendStrategy {
    Compatible,
    All,
}
impl AppendStrategy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::All => "all",
        }
    }
}
impl std::ops::Deref for AppendStrategy {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl PartialEq<&str> for AppendStrategy {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::fmt::Display for AppendStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OnlineState {
    Review,
    Running,
    Completed,
    Cancelled,
    Failed,
}
impl OnlineState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }
}
impl std::ops::Deref for OnlineState {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl PartialEq<&str> for OnlineState {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::fmt::Display for OnlineState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OnlineItemState {
    Compatible,
    Incompatible,
    Unresolved,
    QueryFailed,
}
impl OnlineItemState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Compatible => "compatible",
            Self::Incompatible => "incompatible",
            Self::Unresolved => "unresolved",
            Self::QueryFailed => "queryFailed",
        }
    }
}
impl std::ops::Deref for OnlineItemState {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}
impl PartialEq<&str> for OnlineItemState {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}
impl std::fmt::Display for OnlineItemState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
