use super::{instances::InstanceError, transactions::TransactionError};
use crate::domain::CommandError;

impl From<TransactionError> for CommandError {
    fn from(error: TransactionError) -> Self {
        match error {
            TransactionError::Io(e) => e.into(),
            TransactionError::Database(e) => e.into(),
            TransactionError::InstanceBusy | TransactionError::DataBusy => {
                Self::new("busy", error.to_string())
            }
            other => Self::new(other.code(), other.to_string()),
        }
    }
}
impl From<InstanceError> for CommandError {
    fn from(error: InstanceError) -> Self {
        match error {
            InstanceError::Io(e) => e.into(),
            InstanceError::Database(e) => e.into(),
            InstanceError::Directory(e) => e.into(),
            InstanceError::Busy => Self::new("busy", error.to_string()),
            InstanceError::Cancelled => Self::new("cancelled", error.to_string()),
            other => Self::new(other.code(), other.to_string()),
        }
    }
}
