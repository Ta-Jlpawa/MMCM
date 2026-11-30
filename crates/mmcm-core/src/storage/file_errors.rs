//! 当前与旧文件流程共用的错误定义；旧入口只重导出类型。
use crate::{
    CoreError,
    adapters::config::{self, ConfigError},
};
use std::io;

#[derive(Debug, thiserror::Error)]
pub enum TransactionError {
    #[error("文件访问失败：{0}")]
    Io(#[from] io::Error),
    #[error("操作日志访问失败：{0}")]
    Database(#[from] rusqlite::Error),
    #[error("配置预览失败：{0}")]
    Config(#[from] ConfigError),
    #[error("核心初始化失败：{0}")]
    Core(#[from] CoreError),
    #[error("操作日志内容无效")]
    InvalidJournal,
    #[error("日志序列化失败：{0}")]
    Serialization(#[from] serde_json::Error),
    #[error("游戏根目录无效或不是本地绝对路径")]
    InvalidRoot,
    #[error("配置相对路径无效")]
    InvalidRelativePath,
    #[error("配置路径含重解析点或超出实例范围")]
    OutsideRoot,
    #[error("不支持修改共享硬链接或重解析文件")]
    SharedOrLinkedFile,
    #[error("实例物理目录已变化")]
    RootChanged,
    #[error("源配置已变化，请重新生成计划")]
    FileChanged,
    #[error("另一个任务正在写入同一物理实例")]
    InstanceBusy,
    #[error("程序数据目录正在被另一个写任务使用")]
    DataBusy,
    #[error("目标文件为只读")]
    ReadOnly,
    #[error("剩余空间不足以保存快照和暂存文件")]
    InsufficientSpace,
    #[error("文件超过当前事务预算")]
    ResourceLimit,
    #[error("快照缺失或内容指纹不一致")]
    SnapshotInvalid,
    #[error("文件有后续外部修改，不能直接恢复")]
    RecoveryConflict,
    #[error("需要先处理实例中未完成的操作")]
    PendingRecovery,
    #[error("操作记录不存在")]
    OperationMissing,
    #[error("落盘校验失败，需要恢复")]
    VerificationFailed,
    #[error("操作 {operation_id} 失败：{source}")]
    OperationFailed {
        operation_id: String,
        #[source]
        source: Box<TransactionError>,
    },
}

impl TransactionError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(error) if matches!(error.raw_os_error(), Some(32 | 33)) => "FILE_IN_USE",
            Self::Io(error) if matches!(error.raw_os_error(), Some(112 | 39)) => {
                "DISK_SPACE_INSUFFICIENT"
            }
            Self::Io(error) if error.kind() == io::ErrorKind::PermissionDenied => {
                "FILE_PERMISSION_DENIED"
            }
            Self::Io(_) => "FILE_IO_FAILED",
            Self::Database(_) => "OPERATION_LOG_FAILED",
            Self::Config(error) => error.code(),
            Self::Core(_) => "CORE_INITIALIZATION_FAILED",
            Self::InvalidJournal | Self::Serialization(_) => "OPERATION_LOG_INVALID",
            Self::InvalidRoot => "INSTANCE_ROOT_INVALID",
            Self::InvalidRelativePath => "CONFIG_PATH_INVALID",
            Self::OutsideRoot => "CONFIG_PATH_OUTSIDE_INSTANCE",
            Self::SharedOrLinkedFile => "CONFIG_FILE_LINKED",
            Self::RootChanged => "INSTANCE_ROOT_CHANGED",
            Self::FileChanged => "PLAN_SOURCE_CHANGED",
            Self::InstanceBusy => "INSTANCE_BUSY",
            Self::DataBusy => "APP_DATA_BUSY",
            Self::ReadOnly => "FILE_READ_ONLY",
            Self::InsufficientSpace => "DISK_SPACE_INSUFFICIENT",
            Self::ResourceLimit => "TRANSACTION_RESOURCE_LIMIT",
            Self::SnapshotInvalid => "SNAPSHOT_INVALID",
            Self::RecoveryConflict => "RECOVERY_CONFLICT",
            Self::PendingRecovery => "INSTANCE_RECOVERY_PENDING",
            Self::OperationMissing => "OPERATION_MISSING",
            Self::VerificationFailed => "FILE_VERIFICATION_FAILED",
            Self::OperationFailed { source, .. } => source.code(),
        }
    }

    pub fn operation_id(&self) -> Option<&str> {
        match self {
            Self::OperationFailed { operation_id, .. } => Some(operation_id),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InstanceError {
    #[error("实例数据访问失败")]
    Io(#[from] std::io::Error),
    #[error("实例索引访问失败")]
    Database(#[from] rusqlite::Error),
    #[error("实例数据格式错误")]
    Json(#[from] serde_json::Error),
    #[error("目录检查失败")]
    Directory(#[from] TransactionError),
    #[error("初始化失败")]
    Core(#[from] CoreError),
    #[error("配置预览失败")]
    Config(#[from] config::ConfigError),
    #[error("配置已被外部修改")]
    ConfigChanged,
    #[error("未找到实例或索引项")]
    NotFound,
    #[error("扫描已取消")]
    Cancelled,
    #[error("扫描任务已达到并发上限")]
    Busy,
    #[error("参数无效")]
    InvalidInput,
    #[error("超出读取预算")]
    Limit,
    #[error("文件路径不安全")]
    UnsafePath,
    #[error("实例物理目录已变化")]
    RootChanged,
}

impl InstanceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotFound => "INDEX_NOT_FOUND",
            Self::Cancelled => "SCAN_CANCELLED",
            Self::Busy => "SCAN_BUSY",
            Self::InvalidInput => "INVALID_INPUT",
            Self::Limit => "SCAN_RESOURCE_LIMIT",
            Self::UnsafePath => "PATH_UNSAFE",
            Self::RootChanged => "INSTANCE_ROOT_CHANGED",
            Self::Directory(error) => error.code(),
            Self::Io(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                "FILE_ACCESS_DENIED"
            }
            Self::Io(_) => "FILE_UNREADABLE",
            Self::Database(_) | Self::Core(_) => "INDEX_DATABASE_ERROR",
            Self::Json(_) => "INDEX_INVALID",
            Self::Config(error) => error.code(),
            Self::ConfigChanged => "CONFIG_CHANGED",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ModOperationError {
    #[error("文件访问失败")]
    Io(#[from] std::io::Error),
    #[error("操作日志访问失败")]
    Database(#[from] rusqlite::Error),
    #[error("数据格式错误")]
    Json(#[from] serde_json::Error),
    #[error("路径或事务验证失败")]
    Transaction(#[from] TransactionError),
    #[error("实例验证失败")]
    Instance(#[from] InstanceError),
    #[error("初始化失败")]
    Core(#[from] CoreError),
    #[error("{0}")]
    Rule(&'static str),
}
impl ModOperationError {
    pub fn code(&self) -> &str {
        match self {
            Self::Rule(code) => code,
            Self::Transaction(error) => error.code(),
            Self::Instance(error) => error.code(),
            Self::Core(_) => "CORE_INITIALIZATION_FAILED",
            Self::Database(_) => "OPERATION_LOG_FAILED",
            Self::Json(_) => "OPERATION_LOG_INVALID",
            Self::Io(error) if matches!(error.raw_os_error(), Some(32 | 33)) => "FILE_IN_USE",
            Self::Io(error) if matches!(error.raw_os_error(), Some(39 | 112)) => {
                "DISK_SPACE_INSUFFICIENT"
            }
            Self::Io(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                "FILE_PERMISSION_DENIED"
            }
            Self::Io(error) if error.kind() == std::io::ErrorKind::AlreadyExists => "TARGET_EXISTS",
            Self::Io(error) if error.kind() == std::io::ErrorKind::WouldBlock => "INSTANCE_BUSY",
            Self::Io(_) => "FILE_IO_FAILED",
        }
    }
}
