//! 凭据独立加密保存；对界面仅暴露状态，活动请求持有租约时禁止更换。
use super::mod_provider::{RemoteError, RemoteResult};
use crate::{domain::PlatformSettingsStatus, storage::PortablePaths};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[derive(Clone)]
pub struct PlatformCredentials {
    path: PathBuf,
    state: Arc<Mutex<State>>,
}
struct State {
    key: Option<String>,
    unreadable: bool,
    active: usize,
    validation: &'static str,
}
pub struct CredentialLease {
    owner: PlatformCredentials,
    key: String,
}
impl CredentialLease {
    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}
impl Drop for CredentialLease {
    fn drop(&mut self) {
        self.owner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active -= 1;
    }
}
impl PlatformCredentials {
    pub fn open(paths: &PortablePaths) -> Self {
        let path = paths.data_root().join("curseforge-key.dpapi");
        let loaded = if path.exists() {
            super::scan::open_read(&path)
                .and_then(|mut f| {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    std::io::Read::by_ref(&mut f)
                        .take(16385)
                        .read_to_end(&mut bytes)?;
                    if bytes.len() > 16384 {
                        return Err(crate::storage::file_errors::InstanceError::Limit);
                    }
                    Ok(bytes)
                })
                .ok()
                .and_then(|v| crypt(&v, false).ok())
                .and_then(|v| String::from_utf8(v).ok())
        } else {
            None
        };
        let unreadable = path.exists() && loaded.is_none();
        Self {
            path,
            state: Arc::new(Mutex::new(State {
                key: loaded,
                unreadable,
                active: 0,
                validation: "unverified",
            })),
        }
    }
    pub fn status(&self) -> PlatformSettingsStatus {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let (state, message) = if s.unreadable {
            (
                "unreadable",
                ui_text!("errors.cannotDecryptKeyForCurrentWindowsUser"),
            )
        } else if s.key.is_none() {
            ("missing", ui_text!("backend.curseforgeAPIKeyNotSet"))
        } else {
            match s.validation {
                "valid" => ("valid", ui_text!("backend.apiKeyVerified")),
                "invalid" => (
                    "invalid",
                    ui_text!("errors.authenticationFailedCheckAPIKey"),
                ),
                "forbidden" => (
                    "forbidden",
                    ui_text!("errors.accessDeniedCheckKeyPermissionsOrPlatform"),
                ),
                _ => (
                    "unverified",
                    ui_text!("backend.savedEncryptedNotYetVerified"),
                ),
            }
        };
        PlatformSettingsStatus {
            configured: s.key.is_some() || s.unreadable,
            busy: s.active > 0,
            state: state.into(),
            message: message.into(),
        }
    }
    pub fn acquire(&self) -> RemoteResult<CredentialLease> {
        let mut s = self.state.lock().map_err(|_| {
            RemoteError::new("internal", ui_text!("errors.credentialStatusUnavailable"))
        })?;
        if s.unreadable {
            return Err(RemoteError::new(
                "credentialUnreadable",
                ui_text!("errors.cannotDecryptCurseForgeKeyReenterItIn"),
            ));
        }
        let key = s.key.clone().ok_or_else(|| {
            RemoteError::new(
                "missingApiKey",
                ui_text!("errors.setACurseForgeAPIKeyUnderSettings"),
            )
        })?;
        s.active += 1;
        Ok(CredentialLease {
            owner: self.clone(),
            key,
        })
    }
    pub fn save(&self, key: Option<String>) -> RemoteResult<PlatformSettingsStatus> {
        let mut s = self.state.lock().map_err(|_| {
            RemoteError::new("internal", ui_text!("errors.credentialStatusUnavailable"))
        })?;
        if s.active > 0 {
            return Err(RemoteError::new(
                "busy",
                ui_text!("errors.waitForCurseForgeRequestsToFinishOr"),
            ));
        }
        let key = key.map(|v| v.trim().to_owned());
        if key.as_ref().is_some_and(|v| {
            v.is_empty() || v.len() > 1024 || !v.bytes().all(|b| (33..=126).contains(&b))
        }) {
            return Err(RemoteError::new(
                "invalidApiKey",
                ui_text!("errors.enterAValidCurseForgeDeveloperAPIKey"),
            ));
        }
        let parent = self.path.parent().expect("凭据位于数据目录");
        let _guard = crate::storage::platform::directory_guard(parent)
            .map_err(|_| RemoteError::new("io", ui_text!("errors.cannotAccessCredentialFolder")))?;
        if let Some(key) = &key {
            let encrypted = crypt(key.as_bytes(), true)?;
            let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| {
                RemoteError::new("io", ui_text!("errors.cannotCreateCredentialFile"))
            })?;
            file.write_all(&encrypted)
                .and_then(|_| file.as_file().sync_all())
                .map_err(|_| {
                    RemoteError::new("io", ui_text!("errors.cannotWriteCredentialFile"))
                })?;
            file.persist(&self.path)
                .map_err(|_| RemoteError::new("io", ui_text!("errors.cannotSaveCredentialFile")))?;
        } else if self.path.exists() {
            fs::remove_file(&self.path).map_err(|_| {
                RemoteError::new("io", ui_text!("errors.cannotRemoveCredentialFile"))
            })?;
        }
        s.key = key;
        s.unreadable = false;
        s.validation = "unverified";
        drop(s);
        Ok(self.status())
    }
    pub(crate) fn validated(&self, result: &RemoteResult<()>) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.validation = match result {
            Ok(_) => "valid",
            Err(e) if e.code == "invalidApiKey" => "invalid",
            Err(e) if e.code == "forbidden" => "forbidden",
            _ => "unverified",
        };
    }
}

#[cfg(windows)]
fn crypt(input: &[u8], protect: bool) -> RemoteResult<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    let data = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // DPAPI 输出由系统分配，复制后始终使用 LocalFree 释放。
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &data,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &data,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(RemoteError::new(
            "credentialUnreadable",
            ui_text!("errors.windowsCredentialEncryptionOrDecryptionFailed"),
        ));
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(bytes)
}
#[cfg(not(windows))]
fn crypt(_: &[u8], _: bool) -> RemoteResult<Vec<u8>> {
    Err(RemoteError::new(
        "unsupported",
        ui_text!("errors.encryptedKeyStorageUnsupportedOnThisPlatform"),
    ))
}
