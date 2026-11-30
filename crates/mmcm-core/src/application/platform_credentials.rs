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
                "密钥无法在当前 Windows 用户下解密，请重新输入。",
            )
        } else if s.key.is_none() {
            ("missing", "未配置 CurseForge API Key")
        } else {
            match s.validation {
                "valid" => ("valid", "API Key 验证通过"),
                "invalid" => ("invalid", "认证失败，请检查 API Key"),
                "forbidden" => ("forbidden", "访问被拒绝，请检查密钥权限或平台限制"),
                _ => ("unverified", "已加密保存，尚未验证"),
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
        let mut s = self
            .state
            .lock()
            .map_err(|_| RemoteError::new("internal", "凭据状态不可用"))?;
        if s.unreadable {
            return Err(RemoteError::new(
                "credentialUnreadable",
                "CurseForge 密钥无法解密，请在设置中重新输入",
            ));
        }
        let key = s.key.clone().ok_or_else(|| {
            RemoteError::new(
                "missingApiKey",
                "需要 CurseForge API Key，请在设置 → 模组平台设置中配置",
            )
        })?;
        s.active += 1;
        Ok(CredentialLease {
            owner: self.clone(),
            key,
        })
    }
    pub fn save(&self, key: Option<String>) -> RemoteResult<PlatformSettingsStatus> {
        let mut s = self
            .state
            .lock()
            .map_err(|_| RemoteError::new("internal", "凭据状态不可用"))?;
        if s.active > 0 {
            return Err(RemoteError::new(
                "busy",
                "CurseForge 请求正在执行，请完成或取消后修改密钥",
            ));
        }
        let key = key.map(|v| v.trim().to_owned());
        if key.as_ref().is_some_and(|v| {
            v.is_empty() || v.len() > 1024 || !v.bytes().all(|b| (33..=126).contains(&b))
        }) {
            return Err(RemoteError::new(
                "invalidApiKey",
                "请输入有效的 CurseForge 开发者 API Key",
            ));
        }
        let parent = self.path.parent().expect("凭据位于数据目录");
        let _guard = crate::storage::platform::directory_guard(parent)
            .map_err(|_| RemoteError::new("io", "无法访问凭据目录"))?;
        if let Some(key) = &key {
            let encrypted = crypt(key.as_bytes(), true)?;
            let mut file = tempfile::NamedTempFile::new_in(parent)
                .map_err(|_| RemoteError::new("io", "无法创建凭据文件"))?;
            file.write_all(&encrypted)
                .and_then(|_| file.as_file().sync_all())
                .map_err(|_| RemoteError::new("io", "无法写入凭据文件"))?;
            file.persist(&self.path)
                .map_err(|_| RemoteError::new("io", "无法保存凭据文件"))?;
        } else if self.path.exists() {
            fs::remove_file(&self.path).map_err(|_| RemoteError::new("io", "无法清除凭据文件"))?;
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
            "Windows 凭据加密或解密失败",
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
        "当前平台尚不支持密钥加密保存",
    ))
}
