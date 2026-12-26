//! 按设置为同一平台的文件依次使用官方源和 MCIM。
use super::mod_provider::*;
use crate::domain::*;
use std::{
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicBool},
};

pub(super) struct PlatformSources {
    pub platform: ModPlatform,
    pub settings: Arc<Mutex<DownloadSources>>,
    pub official: Arc<dyn ModProvider>,
    pub mirror: Arc<dyn ModProvider>,
}

impl PlatformSources {
    fn run<T>(
        &self,
        cancel: &AtomicBool,
        downloading: bool,
        mut request: impl FnMut(&dyn ModProvider) -> RemoteResult<T>,
    ) -> RemoteResult<T> {
        let settings = *self.settings.lock().map_err(|_| {
            RemoteError::new(
                "internal",
                ui_text!("errors.downloadPreferencesUnavailable"),
            )
        })?;
        cancelled(cancel)?;
        let mut failures = Vec::new();
        for source in settings.ordered_for(self.platform) {
            cancelled(cancel)?;
            let provider = if source == DownloadSource::Mcim {
                &self.mirror
            } else {
                &self.official
            };
            if !failures.is_empty() && Arc::ptr_eq(&self.official, &self.mirror) {
                break;
            }
            match request(provider.as_ref()) {
                Err(e) if can_try_next(&e.code) => failures.push((source, e)),
                result => return result,
            }
        }
        cancelled(cancel)?;
        let Some((_, last)) = failures.last() else {
            return Err(source_disabled(self.platform));
        };
        if !downloading && failures.len() == 1 {
            return Err(last.clone());
        }
        // 某个来源的缺项不应掩盖其他来源的连接错误。
        let code = if downloading {
            "sourcesUnavailable"
        } else {
            failures
                .iter()
                .rev()
                .find(|(_, e)| !matches!(e.code.as_str(), "notFound" | "fileNotFound"))
                .map_or(last.code.as_str(), |(_, e)| e.code.as_str())
        };
        let detail = failures
            .iter()
            .map(|(source, e)| format!("{} · {e}", source.label()))
            .collect::<Vec<_>>()
            .join("\n");
        Err(RemoteError::new(
            code,
            if downloading {
                format!(
                    ui_text!("errors.missingModNoApplicableSourcesAvailableN"),
                    detail = detail
                )
            } else {
                detail
            },
        ))
    }

    fn list<T>(
        &self,
        cancel: &AtomicBool,
        mut request: impl FnMut(&dyn ModProvider) -> RemoteResult<Vec<T>>,
    ) -> RemoteResult<Vec<T>> {
        match self.run(cancel, false, |provider| {
            let result = request(provider)?;
            if result.is_empty() {
                Err(RemoteError::new(
                    "notFound",
                    ui_text!("errors.noMatchFromThisSource"),
                ))
            } else {
                Ok(result)
            }
        }) {
            Err(e) if matches!(e.code.as_str(), "notFound" | "fileNotFound") => Ok(vec![]),
            result => result,
        }
    }
}

pub(super) fn source_disabled(platform: ModPlatform) -> RemoteError {
    RemoteError::new(
        "sourceDisabled",
        match platform {
            ModPlatform::Modrinth => ui_text!("errors.enableModrinthOrMCIMInSettings"),
            ModPlatform::Curseforge => ui_text!("errors.enableCurseForgeOrMCIMInSettings"),
        },
    )
}

pub(super) fn can_try_next(code: &str) -> bool {
    matches!(
        code,
        "missingApiKey"
            | "invalidApiKey"
            | "credentialUnreadable"
            | "forbidden"
            | "network"
            | "download"
            | "downloadInterrupted"
            | "rateLimited"
            | "retryLater"
            | "notFound"
            | "fileNotFound"
            | "unavailable"
            | "accessCondition"
            | "integrity"
            | "checksum"
    )
}

impl ModProvider for PlatformSources {
    fn ensure_available(&self) -> RemoteResult<()> {
        self.run(&AtomicBool::new(false), false, |source| {
            source.ensure_available()
        })
    }
    fn identify(&self, hash: &str, cancel: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>> {
        self.list(cancel, |source| source.identify(hash, cancel))
    }
    fn identify_pack(
        &self,
        ids: &[String],
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        self.list(cancel, |source| source.identify_pack(ids, cancel))
    }
    fn versions(
        &self,
        id: &str,
        mc: &str,
        loader: &str,
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        self.list(cancel, |source| source.versions(id, mc, loader, cancel))
    }
    fn version(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<RemoteVersion> {
        self.run(cancel, false, |source| source.version(id, cancel))
    }
    fn search(&self, query: &str, cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        self.run(cancel, false, |source| source.search(query, cancel))
    }
    fn project(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<OnlineProject> {
        self.run(cancel, false, |source| source.project(id, cancel))
    }
    fn projects(&self, ids: &[String], cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        self.run(cancel, false, |source| source.projects(ids, cancel))
    }
    fn pack_file(&self, reference: &FileRef, cancel: &AtomicBool) -> RemoteResult<FixedPackFile> {
        let mut missing = None;
        let result = self.run(cancel, false, |source| {
            let file = source.pack_file(reference, cancel)?;
            if let Some(reason) = file
                .unavailable
                .as_ref()
                .filter(|e| e.code == "fileNotFound")
            {
                let error = reason.clone();
                missing = Some(file);
                Err(error)
            } else {
                Ok(file)
            }
        });
        match (result, missing) {
            (Err(error), Some(mut file)) if can_try_next(&error.code) => {
                file.unavailable = Some(
                    if matches!(error.code.as_str(), "notFound" | "fileNotFound") {
                        RemoteError::new("fileNotFound", error.message)
                    } else {
                        RemoteError::new("sourcesUnavailable", error.message)
                    },
                );
                Ok(file)
            }
            (result, _) => result,
        }
    }
    fn download_pack_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.download_pack_file_with_budget(reference, file, target, cancel, progress, None)
    }
    fn download_pack_file_with_budget(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        budget: Option<&crate::application::modpacks::transfer::ModTransfer<'_>>,
    ) -> RemoteResult<()> {
        let mut started = false;
        self.run(cancel, true, |source| {
            if started {
                progress(0, file.size);
            }
            started = true;
            source
                .download_pack_file_with_budget(reference, file, target, cancel, progress, budget)
                .map_err(|mut e| {
                    // 单个源未给出地址时继续尝试其他已启用的固定文件源。
                    if e.code == "downloadRestricted" {
                        e.code = "accessCondition".into();
                    }
                    e
                })
        })
    }
    fn download_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        let mut started = false;
        self.run(cancel, true, |source| {
            if started {
                progress(0, file.size);
            }
            started = true;
            source.download_file(reference, file, target, cancel, progress)
        })
    }
    fn download(
        &self,
        _file: &RemoteFile,
        _target: &Path,
        _cancel: &AtomicBool,
        _progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        Err(RemoteError::new(
            "invalid",
            ui_text!("errors.platformDownloadRequiresProjectAndFileIDs"),
        ))
    }
}
