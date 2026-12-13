//! 对用户确认的共享冲突准备替换文件，再备份并安装。
use super::{
    files,
    http::{DownloadKind, DownloadSpec, PackHttp},
    session::Job,
};
use crate::{
    adapters::modpack::{Result, error},
    domain::PackHashes,
    storage::platform,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::AtomicBool},
};

#[derive(Default)]
pub(super) struct RepairOffers(Mutex<BTreeMap<String, RepairOffer>>);

pub(super) enum Replacement {
    OfficialDownload(String),
    VerifiedStaging(PathBuf),
}

pub(super) struct RepairOffer {
    pub path: String,
    replacement: Replacement,
    expected: PackHashes,
    bytes: Option<u64>,
    original: PackHashes,
    original_bytes: u64,
}

impl RepairOffers {
    pub fn take(&self, message: &str) -> Option<RepairOffer> {
        let mut offers = self.0.lock().unwrap();
        let offer = offers.remove(message);
        offers.clear();
        offer
    }
}

pub(super) fn check_shared(
    path: &Path,
    relative: &str,
    expected: &PackHashes,
    bytes: Option<u64>,
    cancel: &AtomicBool,
    repair: Option<(&RepairOffers, Replacement)>,
) -> Result<()> {
    files::verify_shared(
        path,
        relative,
        expected,
        bytes,
        cancel,
        |message, original, original_bytes| {
            if let Some((offers, replacement)) = repair {
                offers.0.lock().unwrap().insert(
                    message.into(),
                    RepairOffer {
                        path: relative.into(),
                        replacement,
                        expected: expected.clone(),
                        bytes,
                        original,
                        original_bytes,
                    },
                );
            }
        },
    )
}

impl RepairOffer {
    pub fn prepare(&self, http: &PackHttp, output: &Path, job: &Job) -> Result<()> {
        match &self.replacement {
            Replacement::OfficialDownload(url) => http.download_for_import(
                DownloadSpec {
                    url,
                    kind: DownloadKind::Environment,
                    hashes: &self.expected,
                    size: self.bytes,
                },
                &self.path,
                output,
                job,
            )?,
            Replacement::VerifiedStaging(source) => {
                files::copy(source, output, &self.expected, &job.cancel, &mut |_, _| {})?;
                job.download_reused(&self.path);
            }
        }
        files::verify(output, &self.expected, self.bytes, &job.cancel)?;
        Ok(())
    }

    pub fn install(
        &self,
        root: &Path,
        replacement: &Path,
        cancel: &AtomicBool,
    ) -> Result<Option<PathBuf>> {
        let original = files::child(root, &self.path)?;
        let _guards = files::mkdir_parents(root, &self.path)?;
        let (observed, bytes) = match std::fs::symlink_metadata(&original) {
            Ok(_) => files::hashes(&original, cancel)?,
            Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(failure) => return Err(failure.into()),
        };
        if self.bytes.is_none_or(|expected| expected == bytes)
            && files::matches(&observed, &self.expected)
        {
            return Ok(None);
        }
        if bytes != self.original_bytes || !files::matches(&observed, &self.original) {
            return Err(error(
                "sourceChanged",
                ui_text!("errors.sharedFileChangedWhileAwaitingConfirmationRetry"),
            ));
        }
        let backup_name = format!(".mmcm-pack-repair/{}/{}", uuid::Uuid::new_v4(), self.path);
        let _backup_guards = files::mkdir_parents(root, &backup_name)?;
        let backup = files::child(root, &backup_name)?;
        files::cancelled(cancel)?;
        platform::install_new(&backup, &original)?;
        // 移入备份后再校验原件，避免误替换复核与改名之间被外部修改的文件。
        let install = (|| {
            files::verify(
                &backup,
                &self.original,
                Some(self.original_bytes),
                &AtomicBool::new(false),
            )?;
            platform::install_new(&original, replacement)?;
            Ok(())
        })();
        if let Err(failure) = install {
            if let Err(restore) = platform::install_new(&original, &backup) {
                let mut e = error(
                    "repairRollbackIncomplete",
                    format!(
                        ui_text!("errors.repairWriteFailedRestoreFailed"),
                        failure = failure,
                        restore = restore
                    ),
                );
                e.residuals.push(backup.display().to_string());
                return Err(e);
            }
            return Err(failure);
        }
        Ok(Some(backup))
    }
}
