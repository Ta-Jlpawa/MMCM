//! 平台受控的流式下载；认证与重定向白名单不跨平台复用。
use crate::{
    application::mod_provider::{RemoteError, RemoteResult, cancelled},
    domain::*,
};
use reqwest::blocking::{Client, Response};
use sha1::Sha1;
use sha2::{Digest, Sha512};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};
pub(crate) const MODRINTH_CDN: &str = "cdn.modrinth.com";
pub(crate) const MCIM_HOST: &str = "mod.mcimirror.top";

pub(crate) fn modrinth_mirror_url(url: &reqwest::Url) -> Option<reqwest::Url> {
    if url.host_str() != Some(MODRINTH_CDN) || !allowed_modrinth_mirror(url) {
        return None;
    }
    let mut mirror = url.clone();
    mirror.set_host(Some(MCIM_HOST)).ok()?;
    Some(mirror)
}
pub(crate) fn allowed_modrinth_mirror(url: &reqwest::Url) -> bool {
    url.path().starts_with("/data/")
        && url.query().is_none()
        && matches!(url.host_str(), Some(MCIM_HOST | MODRINTH_CDN))
}

pub(crate) struct DownloadTransport<'a> {
    pub client: &'a Client,
    pub platform: ModPlatform,
    pub key: Option<&'a str>,
    pub mcim: bool,
    #[cfg(feature = "transaction-test-hooks")]
    pub test_origin: Option<&'a str>,
}
impl DownloadTransport<'_> {
    fn allowed(&self, url: &reqwest::Url) -> bool {
        url.scheme() == "https"
            && url.port_or_known_default() == Some(443)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && match self.platform {
                ModPlatform::Modrinth if self.mcim => allowed_modrinth_mirror(url),
                ModPlatform::Modrinth => url.host_str() == Some(MODRINTH_CDN),
                ModPlatform::Curseforge if self.mcim => {
                    url.path().starts_with("/files/")
                        && matches!(
                            url.host_str(),
                            Some(MCIM_HOST | "edge.forgecdn.net" | "mediafilez.forgecdn.net")
                        )
                }
                ModPlatform::Curseforge => matches!(
                    url.host_str(),
                    Some("edge.forgecdn.net" | "mediafilez.forgecdn.net")
                ),
            }
    }
    fn request(&self, url: reqwest::Url, cancel: &AtomicBool) -> RemoteResult<Response> {
        self.request_range(url, cancel, None)
    }
    fn request_range(
        &self,
        mut url: reqwest::Url,
        cancel: &AtomicBool,
        range: Option<crate::application::modpacks::transfer::ByteRange<'_>>,
    ) -> RemoteResult<Response> {
        for _ in 0..6 {
            cancelled(cancel)?;
            if !self.allowed(&url) {
                return Err(RemoteError::new(
                    "restricted",
                    ui_text!("errors.unsupportedDownloadURL"),
                ));
            }
            #[cfg(feature = "transaction-test-hooks")]
            let request_url = if let Some(origin) = self.test_origin {
                let mut local = reqwest::Url::parse(origin).expect("已验证回环地址");
                if self.mcim {
                    local.set_path(&format!(
                        "/{}{}",
                        url.host_str().unwrap_or_default(),
                        url.path()
                    ));
                }
                local
            } else {
                url.clone()
            };
            #[cfg(not(feature = "transaction-test-hooks"))]
            let request_url = url.clone();
            let mut request = crate::application::modpacks::transfer::headers(
                self.client.get(request_url),
                range,
            );
            if let Some(key) = self.key.filter(|_| !self.mcim) {
                let mut header = reqwest::header::HeaderValue::from_str(key).map_err(|_| {
                    RemoteError::new("invalidApiKey", ui_text!("errors.invalidAPIKeyFormat"))
                })?;
                header.set_sensitive(true);
                request = request.header("x-api-key", header);
            }
            let response = request.send().map_err(|_| {
                RemoteError::new(
                    "download",
                    ui_text!("errors.cannotStartDownloadCheckYourNetworkAnd"),
                )
            })?;
            if !response.status().is_redirection() {
                return Ok(response);
            }
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| {
                    RemoteError::new("restricted", ui_text!("errors.invalidRedirect"))
                })?;
            url = url
                .join(location)
                .map_err(|_| RemoteError::new("restricted", ui_text!("errors.invalidRedirect")))?;
        }
        Err(RemoteError::new(
            "restricted",
            ui_text!("errors.tooManyRedirects"),
        ))
    }
    pub fn download(
        &self,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.download_budget(
            file,
            target,
            cancel,
            progress,
            512 * 1024 * 1024,
            Duration::from_secs(900),
        )
    }
    pub fn download_pack(
        &self,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.download_budget(
            file,
            target,
            cancel,
            progress,
            crate::adapters::modpack::MAX_FILE,
            Duration::from_secs(3600),
        )
        .map_err(|error| {
            if error.code == "checksum" {
                RemoteError::new("integrity", error.message)
            } else {
                error
            }
        })
    }
    pub(crate) fn download_pack_mod(
        &self,
        file: &RemoteFile,
        expected: &crate::domain::PackHashes,
        target: &Path,
        budget: &crate::application::modpacks::transfer::ModTransfer<'_>,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        let url = reqwest::Url::parse(&file.url)
            .map_err(|_| RemoteError::new("restricted", ui_text!("errors.invalidDownloadURL")))?;
        if file.size == 0 {
            return Err(RemoteError::new(
                "restricted",
                ui_text!("errors.invalidFileSize"),
            ));
        }
        crate::application::modpacks::transfer::download(
            target,
            expected,
            Some(file.size),
            budget,
            cancel,
            progress,
            &|range| {
                let response = self.request_range(url.clone(), cancel, range)?;
                let code = response.status().as_u16();
                if matches!(code, 200 | 206 | 416 | 429 | 500..=599) {
                    return Ok(response);
                }
                let reason = match code {
                    401 if self.key.is_some() => "invalidApiKey",
                    401 | 403 => "forbidden",
                    404 | 410 => "notFound",
                    _ => "restricted",
                };
                Err(RemoteError::new(
                    reason,
                    format!(ui_text!("errors.downloadSourceReturnedHTTP"), code = code),
                )
                .into())
            },
        )
        .map_err(|e| RemoteError::new(&e.code, e.message))
    }
    fn download_budget(
        &self,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        limit: u64,
        timeout: Duration,
    ) -> RemoteResult<()> {
        let url = reqwest::Url::parse(&file.url)
            .map_err(|_| RemoteError::new("restricted", ui_text!("errors.invalidDownloadURL")))?;
        if !self.allowed(&url) {
            return Err(RemoteError::new(
                "restricted",
                ui_text!("errors.unsupportedDownloadURL"),
            ));
        }
        if file.size == 0 || file.size > limit {
            return Err(RemoteError::new(
                "restricted",
                ui_text!("errors.unsupportedFileSize"),
            ));
        }
        let mut last = None;
        for attempt in 0..3 {
            cancelled(cancel)?;
            let mut received = 0;
            let mut created = false;
            let mut retry_wait = Duration::from_secs(1 << attempt);
            let run = (|| {
                // blocking Client 的 timeout 限制每次等待；RequestBuilder::timeout 会
                // 额外给整个响应体设置截止时间，不能用于持续传输的大文件。
                crate::storage::diagnostics::count(&crate::storage::diagnostics::CDN_REQUESTS, 1);
                if attempt > 0 {
                    crate::storage::diagnostics::count(
                        &crate::storage::diagnostics::CDN_RETRIES,
                        1,
                    );
                }
                let mut response = self.request(url.clone(), cancel)?;
                let status = response.status().as_u16();
                if !response.status().is_success() {
                    let code = match status {
                        401 if self.key.is_some() => "invalidApiKey",
                        401 | 403 => "forbidden",
                        429 => "rateLimited",
                        500..=599 => "download",
                        404 | 410 => "notFound",
                        _ => "restricted",
                    };
                    if let Some(wait) = super::remote_budget::retry_after(response.headers()) {
                        if wait > Duration::from_secs(60) {
                            return Err(RemoteError::new(
                                "retryLater",
                                format!(
                                    ui_text!("errors.downloadServiceUnavailableHTTPRetryInSeconds"),
                                    status = status,
                                    seconds = wait.as_secs()
                                ),
                            ));
                        }
                        retry_wait = wait;
                    }
                    return Err(RemoteError::new(
                        code,
                        match code {
                            "invalidApiKey" => {
                                ui_text!("errors.curseforgeAuthenticationFailedCheckYourAPIKey")
                                    .into()
                            }
                            "forbidden" if self.mcim => {
                                ui_text!("errors.mcimDeniedDownload").into()
                            }
                            "forbidden" if self.platform == ModPlatform::Curseforge => {
                                ui_text!("errors.curseforgeDeniedAccessCheckKeyPermissionsAnd")
                                    .into()
                            }
                            _ => format!(
                                ui_text!("errors.downloadFailedHTTPTargetUnchanged"),
                                status = status
                            ),
                        },
                    ));
                }
                let mut output = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(target)
                    .map_err(|e| RemoteError::new("disk", e.to_string()))?;
                created = true;
                let mut buffer = [0u8; 65536];
                let mut size = 0;
                let expected = file.digest();
                let mut sha1 = Sha1::new();
                let mut sha512 = Sha512::new();
                let started = Instant::now();
                loop {
                    cancelled(cancel)?;
                    if started.elapsed() > timeout {
                        return Err(RemoteError::new(
                            "download",
                            ui_text!("errors.downloadTimedOutRetryLater"),
                        ));
                    }
                    let n = response.read(&mut buffer).map_err(|e| {
                        RemoteError::new(
                            "downloadInterrupted",
                            format!(
                                ui_text!(
                                    "errors.downloadInterruptedAfterBytesTargetUnchangedRetry"
                                ),
                                size = size,
                                total = file.size,
                                e = e
                            ),
                        )
                    })?;
                    if n == 0 {
                        break;
                    }
                    size += n as u64;
                    received = size;
                    if size > file.size {
                        return Err(RemoteError::new(
                            "checksum",
                            ui_text!("errors.downloadExceedsDeclaredSize"),
                        ));
                    }
                    match expected.algorithm {
                        ChecksumAlgorithm::Sha1 => sha1.update(&buffer[..n]),
                        ChecksumAlgorithm::Sha512 => sha512.update(&buffer[..n]),
                    }
                    output
                        .write_all(&buffer[..n])
                        .map_err(|e| RemoteError::new("disk", e.to_string()))?;
                    progress(size, file.size);
                }
                output
                    .sync_all()
                    .map_err(|e| RemoteError::new("disk", e.to_string()))?;
                if size != file.size {
                    return Err(RemoteError::new(
                        "downloadInterrupted",
                        ui_text!("errors.incompleteDownloadTargetUnchangedRetryThisVersion"),
                    ));
                }
                if expected.valid()
                    && expected.value
                        != match expected.algorithm {
                            ChecksumAlgorithm::Sha1 => format!("{:x}", sha1.finalize()),
                            ChecksumAlgorithm::Sha512 => format!("{:x}", sha512.finalize()),
                        }
                {
                    return Err(RemoteError::new(
                        "checksum",
                        ui_text!("errors.verificationFailedTargetUnchanged"),
                    ));
                }
                Ok(())
            })();
            match run {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if created && let Err(cleanup) = fs::remove_file(target) {
                        return Err(RemoteError::new(
                            "disk",
                            format!(
                                ui_text!("errors.cannotCleanUpPartialDownload"),
                                e = e,
                                path = target.display(),
                                cleanup = cleanup
                            ),
                        ));
                    }
                    if received > 0 || !matches!(e.code.as_str(), "download" | "rateLimited") {
                        return Err(e);
                    }
                    last = Some(e);
                }
            }
            if attempt < 2 {
                delay(retry_wait, cancel)?;
            }
        }
        Err(last.unwrap_or_else(|| RemoteError::new("download", ui_text!("errors.downloadFailed"))))
    }
}
fn delay(wait: Duration, cancel: &AtomicBool) -> RemoteResult<()> {
    let end = Instant::now() + wait;
    while Instant::now() < end {
        cancelled(cancel)?;
        std::thread::sleep(
            Duration::from_millis(50).min(end.saturating_duration_since(Instant::now())),
        );
    }
    Ok(())
}
