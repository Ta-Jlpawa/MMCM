//! 公开整合包文件与官方环境资源的下载策略，不接收任何平台密钥。
use super::transfer::{self, ByteRange, ModTransfer};
use super::{cache::RecentCache, files, session::Job};
use crate::{
    adapters::{
        download_transport::{
            MCIM_HOST, MODRINTH_CDN, allowed_modrinth_mirror, modrinth_mirror_url,
        },
        http_identity::USER_AGENT,
        modpack::{MAX_FILE, MAX_MANIFEST, Result, error},
    },
    domain::{DownloadSource, DownloadSources, ModPlatform, PackFile, PackFileSource, PackHashes},
};
use reqwest::{
    Url,
    blocking::{Client, Response},
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::Path,
    sync::{Arc, Mutex, atomic::AtomicBool},
    time::{Duration, Instant},
};
#[derive(Debug, Clone, Copy)]
pub enum DownloadKind {
    Pack,
    PackWithoutModrinth,
    ModrinthMirror,
    CurseforgeFile { mirror: bool },
    Environment,
    BmclApi,
    Runtime,
}
#[derive(Clone, Copy)]
pub struct DownloadSpec<'a> {
    pub url: &'a str,
    pub kind: DownloadKind,
    pub hashes: &'a PackHashes,
    pub size: Option<u64>,
}
#[derive(Clone, Default)]
pub struct PackHttp {
    clients: Arc<Mutex<BTreeMap<String, (Instant, Client)>>>,
    recent: Option<RecentCache>,
    workers: usize,
    segmented_downloads: bool,
    #[cfg(feature = "transaction-test-hooks")]
    test_origin: Option<String>,
}
impl PackHttp {
    pub fn new() -> Self {
        Self::default()
    }
    pub(super) fn with_import_settings(
        mut self,
        settings: crate::domain::PackImportSettings,
    ) -> Self {
        self.workers = settings.workers();
        self.segmented_downloads = settings.segmented_downloads;
        self
    }
    pub(super) fn mod_budget(&self, files: usize) -> transfer::SegmentBudget {
        transfer::SegmentBudget::new(self.workers(), files, self.segmented_downloads)
    }
    pub(super) fn workers(&self) -> usize {
        self.workers.max(1)
    }
    pub(super) fn with_recent(mut self, cache: RecentCache) -> Self {
        self.recent = Some(cache);
        self
    }
    pub(super) fn recent(&self) -> Option<&RecentCache> {
        self.recent.as_ref()
    }
    pub(super) fn download_public(
        &self,
        file: &PackFile,
        settings: DownloadSources,
        destination: &Path,
        job: &Job,
        budget: Option<&ModTransfer<'_>>,
    ) -> Result<Option<String>> {
        let mut downloaded = None;
        let PackFileSource::Public { hashes, .. } = &file.source else {
            return Err(error("invalidEntry", ui_text!("errors.fileHasNoPublicURL")));
        };
        self.obtain_for_import(
            budget,
            (hashes, file.size),
            &file.path,
            destination,
            job,
            |target, progress| {
                downloaded = Some(self.download_public_uncached(
                    file,
                    settings,
                    target,
                    &job.cancel,
                    progress,
                    budget,
                )?);
                Ok(())
            },
        )?;
        Ok(downloaded)
    }

    pub(super) fn download_for_import(
        &self,
        spec: DownloadSpec<'_>,
        path: &str,
        target: &Path,
        job: &Job,
    ) -> Result<()> {
        self.obtain_for_import(
            None,
            (spec.hashes, spec.size),
            path,
            target,
            job,
            |target, progress| self.download_uncached(spec, target, &job.cancel, progress),
        )
    }

    pub(super) fn obtain_for_import(
        &self,
        verified_mod: Option<&ModTransfer<'_>>,
        (hashes, size): (&PackHashes, Option<u64>),
        path: &str,
        target: &Path,
        job: &Job,
        fetch: impl FnOnce(&Path, &mut dyn FnMut(u64, u64)) -> Result<()>,
    ) -> Result<()> {
        let Some(cache) = &self.recent else {
            return job.download(path, size, |progress| fetch(target, progress));
        };
        let mut transferred = false;
        let result = cache.obtain_content(
            verified_mod,
            (hashes, size),
            target,
            &job.cancel,
            &mut |_, _| {},
            |target, _| {
                transferred = true;
                job.download(path, size, |progress| fetch(target, progress))
            },
        );
        if result.is_ok() && !transferred {
            job.download_reused(path);
        }
        result
    }

    pub(super) fn download_public_uncached(
        &self,
        file: &PackFile,
        settings: DownloadSources,
        destination: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        budget: Option<&ModTransfer<'_>>,
    ) -> Result<String> {
        let PackFileSource::Public { urls, hashes } = &file.source else {
            return Err(error("invalidEntry", ui_text!("errors.fileHasNoPublicURL")));
        };
        let mut platform_urls = Vec::new();
        let mut remaining = Vec::new();
        for raw in urls {
            let url = Url::parse(raw)
                .map_err(|_| error("packUrl", ui_text!("errors.invalidDownloadURL")))?;
            if let Some(platform) = file_platform(&url) {
                platform_urls.push((platform, url));
            } else {
                remaining.push(raw);
            }
        }
        let mut started = false;
        let mut download = |url: &str, kind| {
            if started {
                progress(0, file.size.unwrap_or(0));
            }
            started = true;
            if let Some(budget) = budget {
                return transfer::download(
                    destination,
                    hashes,
                    file.size,
                    budget,
                    cancel,
                    progress,
                    &|range| self.response_range(url, kind, cancel, range, true),
                );
            }
            self.download_uncached(
                DownloadSpec {
                    url,
                    kind,
                    hashes,
                    size: file.size,
                },
                destination,
                cancel,
                progress,
            )
        };
        let mut issues = Vec::new();
        let mut tried = std::collections::BTreeSet::new();
        for source in settings.priority {
            for (platform, original) in &platform_urls {
                if !settings.ordered_for(*platform).any(|s| s == source) {
                    continue;
                }
                let Some((url, kind)) = source_url(original, *platform, source) else {
                    continue;
                };
                if !tried.insert(url.clone()) {
                    continue;
                }
                match download(url.as_str(), kind) {
                    Ok(()) => return Ok(url.into()),
                    Err(e)
                        if super::super::platform_sources::can_try_next(&e.code)
                            || matches!(
                                e.code.as_str(),
                                "unsupportedDownloadHost" | "sourceDisabled"
                            ) =>
                    {
                        issues.push(format!("{} · {}", source.label(), e.message));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        let kind = if settings.modrinth {
            DownloadKind::Pack
        } else {
            DownloadKind::PackWithoutModrinth
        };
        let mut public_failure = None;
        for url in remaining {
            match download(url, kind) {
                Ok(()) => return Ok(url.clone()),
                Err(e)
                    if matches!(
                        e.code.as_str(),
                        "cancelled" | "io" | "insufficientSpace" | "accessDenied" | "busy"
                    ) =>
                {
                    return Err(e);
                }
                Err(e) if e.code != "unavailable" || public_failure.is_none() => {
                    public_failure = Some(e)
                }
                Err(_) => {}
            }
        }
        if let Some(e) = public_failure {
            return Err(e);
        }
        if let Some((platform, _)) = platform_urls.first()
            && platform_urls.iter().all(|(p, _)| !settings.allows(*p))
        {
            return Err(super::super::platform_sources::source_disabled(*platform).into());
        }
        if issues.is_empty() {
            Err(error(
                "unavailable",
                ui_text!("errors.allPinnedDownloadURLsUnavailable"),
            ))
        } else {
            Err(error(
                "sourcesUnavailable",
                format!(
                    ui_text!("errors.noApplicableSourcesAvailableN"),
                    detail = issues.join("\n")
                ),
            ))
        }
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_origin(origin: String) -> Result<Self> {
        let u = Url::parse(&origin).map_err(|_| error("packUrl", "测试地址无效"))?;
        if u.scheme() != "http" || u.host_str() != Some("127.0.0.1") {
            return Err(error("packUrl", "只允许回环测试地址"));
        }
        Ok(Self {
            test_origin: Some(origin),
            ..Self::default()
        })
    }
    pub fn json(&self, url: &str, kind: DownloadKind, cancel: &AtomicBool) -> Result<Value> {
        let bytes = self.bytes(url, kind, MAX_MANIFEST, cancel)?;
        serde_json::from_slice(&bytes).map_err(|_| {
            error(
                "invalidMetadata",
                ui_text!("errors.officialMetadataIsNotValidJSON"),
            )
        })
    }
    pub fn bytes(
        &self,
        url: &str,
        kind: DownloadKind,
        limit: u64,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>> {
        environment_fallback(url, kind, cancel, |url, kind| {
            self.read_bytes(url, kind, limit, cancel)
        })
    }
    fn read_bytes(
        &self,
        url: &str,
        kind: DownloadKind,
        limit: u64,
        cancel: &AtomicBool,
    ) -> Result<Vec<u8>> {
        let mut response = self.response(url, kind, cancel)?.take(limit + 1);
        let mut result = vec![];
        let mut buffer = [0u8; 16384];
        let start = Instant::now();
        loop {
            files::cancelled(cancel)?;
            if start.elapsed() > Duration::from_secs(60) {
                return Err(error("network", ui_text!("errors.metadataReadTimedOut")));
            }
            let n = response
                .read(&mut buffer)
                .map_err(|_| error("network", ui_text!("errors.metadataReadInterrupted")))?;
            if n == 0 {
                break;
            }
            result.extend_from_slice(&buffer[..n]);
            if result.len() as u64 > limit {
                return Err(error("packBudget", ui_text!("errors.metadataTooLarge")));
            }
        }
        Ok(result)
    }
    pub fn download(
        &self,
        spec: DownloadSpec<'_>,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        if let Some(cache) = &self.recent {
            return cache.obtain(
                spec.hashes,
                spec.size,
                target,
                cancel,
                progress,
                |target, progress| self.download_uncached(spec, target, cancel, progress),
            );
        }
        self.download_uncached(spec, target, cancel, progress)
    }
    fn download_uncached(
        &self,
        spec: DownloadSpec<'_>,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        let mut first = true;
        environment_fallback(spec.url, spec.kind, cancel, |url, kind| {
            if !first {
                progress(0, spec.size.unwrap_or(0));
            }
            first = false;
            self.download_once(DownloadSpec { url, kind, ..spec }, target, cancel, progress)
        })
    }
    fn download_once(
        &self,
        spec: DownloadSpec<'_>,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        let DownloadSpec {
            url,
            kind,
            hashes: expected,
            size,
        } = spec;
        if size.is_some_and(|n| n > MAX_FILE) {
            return Err(error("packBudget", ui_text!("errors.downloadTooLarge")));
        }
        let mut response = self.response(url, kind, cancel)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)?;
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut total = 0u64;
        let started = Instant::now();
        let result = (|| {
            loop {
                files::cancelled(cancel)?;
                if started.elapsed() > Duration::from_secs(3600) {
                    return Err(error(
                        "downloadInterrupted",
                        ui_text!("errors.downloadExceededOneHourRetry"),
                    ));
                }
                let n = response.read(&mut buffer).map_err(|_| {
                    error(
                        "downloadInterrupted",
                        ui_text!("errors.downloadInterruptedRetryThisFile"),
                    )
                })?;
                if n == 0 {
                    break;
                }
                total += n as u64;
                if total > size.unwrap_or(MAX_FILE) {
                    return Err(error(
                        "integrity",
                        ui_text!("errors.downloadExceedsDeclaredSizeDetail"),
                    ));
                }
                output.write_all(&buffer[..n])?;
                progress(total, size.unwrap_or(0));
            }
            output.sync_all()?;
            Ok(())
        })();
        drop(output);
        let result =
            result.and_then(|()| files::verify(target, expected, size, cancel).map(|_| ()));
        if result.is_err() {
            let _ = fs::remove_file(target);
        }
        result
    }
    fn client(&self, host: &str, port: u16) -> Result<Client> {
        let authority = format!("{host}:{port}");
        let mut clients = self
            .clients
            .lock()
            .map_err(|_| error("internal", ui_text!("errors.connectionCacheUnavailable")))?;
        if let Some((created, client)) = clients.get(&authority)
            && created.elapsed() < Duration::from_secs(60)
        {
            return Ok(client.clone());
        }
        let addresses: Vec<SocketAddr> = (host, port)
            .to_socket_addrs()
            .map_err(|_| error("network", ui_text!("errors.cannotResolveDownloadHost")))?
            .collect();
        if addresses.is_empty() || addresses.iter().any(|a| !public_ip(a.ip())) {
            return Err(error(
                "packUrl",
                ui_text!("errors.downloadHostResolvesToAPrivateAddress"),
            ));
        }
        // 连接复用仍固定本轮已校验的公网 DNS 结果，不使用系统代理重新解析。
        let client = Client::builder()
            .no_proxy()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .resolve_to_addrs(host, &addresses)
            .build()
            .map_err(|_| error("network", ui_text!("errors.cannotCreateDownloadConnection")))?;
        clients.insert(authority, (Instant::now(), client.clone()));
        Ok(client)
    }
    fn response(&self, url: &str, kind: DownloadKind, cancel: &AtomicBool) -> Result<Response> {
        self.response_range(url, kind, cancel, None, false)
    }
    fn response_range(
        &self,
        url: &str,
        kind: DownloadKind,
        cancel: &AtomicBool,
        range: Option<ByteRange<'_>>,
        mod_transfer: bool,
    ) -> Result<Response> {
        let check_status = |response: Response| {
            if mod_transfer && matches!(response.status().as_u16(), 416 | 429 | 500..=599) {
                Ok(response)
            } else {
                checked(response)
            }
        };
        let mut url =
            Url::parse(url).map_err(|_| error("packUrl", ui_text!("errors.invalidDownloadURL")))?;
        for hop in 0..6 {
            files::cancelled(cancel)?;
            if matches!(kind, DownloadKind::BmclApi) && hop > 0 {
                // BMCLAPI 可委派到使用独立域名及端口的分发节点，每一跳仍固定公网 DNS。
                validate_https(&url, true)?;
            } else {
                validate_url(&url, kind)?;
            }
            #[cfg(feature = "transaction-test-hooks")]
            if let Some(origin) = &self.test_origin {
                let mut testing = Url::parse(origin).expect("已验证测试地址");
                if matches!(url.host_str(), Some(MCIM_HOST | BMCL_HOST)) {
                    testing.set_path(&format!("/{}{}", url.host_str().unwrap(), url.path()));
                } else {
                    testing.set_path(url.path());
                }
                testing.set_query(url.query());
                let builder = Client::builder()
                    .no_proxy()
                    .timeout(Duration::from_secs(3))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|_| error("network", ui_text!("errors.clientUnavailable")))?
                    .get(testing);
                let response = transfer::headers(builder, range)
                    .send()
                    .map_err(|_| error("network", "测试连接失败"))?;
                if response.status().is_redirection() {
                    url = redirect(&url, &response, kind)?;
                    continue;
                }
                return check_status(response);
            }
            let host = url
                .host_str()
                .ok_or_else(|| error("packUrl", ui_text!("errors.missingDownloadHost")))?;
            let client = self.client(host, url.port_or_known_default().unwrap_or(443))?;
            let response = transfer::headers(client.get(url.clone()), range)
                .send()
                .map_err(|e| {
                    let reason = if e.is_timeout() {
                        ui_text!("errors.connectionOrResponseTimedOut")
                    } else {
                        ui_text!("errors.cannotConnect")
                    };
                    error(
                        "network",
                        format!(
                            ui_text!("errors.checkYourNetworkAndRetry"),
                            host = host,
                            reason = reason
                        ),
                    )
                })?;
            if response.status().is_redirection() {
                url = redirect(&url, &response, kind)?;
                continue;
            }
            return check_status(response);
        }
        Err(error("packUrl", ui_text!("errors.redirectLimitExceeded")))
    }
}
fn redirect(base: &Url, response: &Response, kind: DownloadKind) -> Result<Url> {
    let value = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| error("packUrl", ui_text!("errors.invalidRedirectDetail")))?;
    let next = base
        .join(value)
        .map_err(|_| error("packUrl", ui_text!("errors.invalidRedirectDetail")))?;
    // 官方镜像入口和 CERNET 调度入口可选择节点，普通分发节点只跟随同源跳转。
    if matches!(kind, DownloadKind::BmclApi)
        && base.host_str() != Some(BMCL_HOST)
        && !(base.host_str() == Some("mirrors.cernet.edu.cn")
            && base.path().starts_with("/bmclapi/"))
        && next.origin() != base.origin()
    {
        return Err(error(
            "packUrl",
            ui_text!("errors.bmclapiRedirectedToAnUnauthorizedHost"),
        ));
    }
    Ok(next)
}
fn checked(response: Response) -> Result<Response> {
    let code = response.status().as_u16();
    if response.status().is_success() {
        return Ok(response);
    }
    Err(error(
        match code {
            404 | 410 => "unavailable",
            401 | 403 => "accessCondition",
            429 => "rateLimited",
            _ => "network",
        },
        format!(ui_text!("errors.downloadSourceReturnedHTTP"), code = code),
    ))
}
fn forge_file(url: &Url) -> bool {
    matches!(
        url.host_str(),
        Some("edge.forgecdn.net" | "mediafilez.forgecdn.net" | MCIM_HOST)
    ) && url.path().starts_with("/files/")
        && url.query().is_none()
}
fn file_platform(url: &Url) -> Option<ModPlatform> {
    if url.host_str() == Some(MODRINTH_CDN) || allowed_modrinth_mirror(url) {
        Some(ModPlatform::Modrinth)
    } else if forge_file(url) {
        Some(ModPlatform::Curseforge)
    } else {
        None
    }
}
fn source_url(
    original: &Url,
    platform: ModPlatform,
    source: DownloadSource,
) -> Option<(Url, DownloadKind)> {
    let mut url = original.clone();
    let mirror = source == DownloadSource::Mcim;
    let kind = match platform {
        ModPlatform::Modrinth => {
            url.set_host(Some(MODRINTH_CDN)).ok()?;
            if mirror {
                url = modrinth_mirror_url(&url)?;
                DownloadKind::ModrinthMirror
            } else {
                DownloadKind::Pack
            }
        }
        ModPlatform::Curseforge => {
            if mirror {
                url.set_host(Some(MCIM_HOST)).ok()?;
            } else if url.host_str() == Some(MCIM_HOST) {
                url.set_host(Some("edge.forgecdn.net")).ok()?;
            }
            DownloadKind::CurseforgeFile { mirror }
        }
    };
    Some((url, kind))
}
const BMCL_HOST: &str = "bmclapi2.bangbang93.com";

pub(super) fn bmcl_url(raw: &str) -> Option<Url> {
    let mut url = Url::parse(raw).ok()?;
    validate_url(&url, DownloadKind::Environment).ok()?;
    let path = match url.host_str()? {
        "maven.neoforged.net" => format!("/maven/{}", url.path().strip_prefix("/releases/")?),
        "maven.minecraftforge.net" | "maven.fabricmc.net" | "libraries.minecraft.net" => {
            format!("/maven{}", url.path())
        }
        "meta.fabricmc.net" => format!("/fabric-meta{}", url.path()),
        "resources.download.minecraft.net" => format!("/assets{}", url.path()),
        "piston-data.mojang.com"
        | "piston-meta.mojang.com"
        | "launcher.mojang.com"
        | "launchermeta.mojang.com" => url.path().to_owned(),
        _ => return None,
    };
    url.set_host(Some(BMCL_HOST)).ok()?;
    url.set_path(&path);
    Some(url)
}

pub(super) fn source_unavailable(e: &crate::domain::CommandError) -> bool {
    matches!(
        e.code.as_str(),
        "network" | "downloadInterrupted" | "rateLimited" | "unavailable" | "accessCondition"
    )
}
fn environment_fallback<T>(
    url: &str,
    kind: DownloadKind,
    cancel: &AtomicBool,
    mut fetch: impl FnMut(&str, DownloadKind) -> Result<T>,
) -> Result<T> {
    let official = match fetch(url, kind) {
        Err(e) if matches!(kind, DownloadKind::Environment) && source_unavailable(&e) => e,
        result => return result,
    };
    files::cancelled(cancel)?;
    let Some(mirror) = bmcl_url(url) else {
        return Err(official);
    };
    fetch(mirror.as_str(), DownloadKind::BmclApi).map_err(|mut e| {
        if e.code != "cancelled" {
            e.message = format!(
                ui_text!("errors.officialBMCLAPI"),
                official = official.message,
                mirror = e.message
            );
            e.ui = crate::domain::UiMessage::describe(&e.message);
        }
        e
    })
}

fn validate_https(url: &Url, allow_node_port: bool) -> Result<()> {
    if url.scheme() != "https"
        || (!allow_node_port && url.port_or_known_default() != Some(443))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(error(
            "packUrl",
            ui_text!("errors.onlyPublicHTTPSDownloadsWithoutCredentialsAre"),
        ));
    }
    if url.query_pairs().any(|(k, _)| {
        matches!(
            k.to_ascii_lowercase().as_str(),
            "api-key" | "apikey" | "access_token" | "password"
        )
    }) {
        return Err(error(
            "packUrl",
            ui_text!("errors.downloadURLCannotContainCredentials"),
        ));
    }
    Ok(())
}
pub fn validate_url(url: &Url, kind: DownloadKind) -> Result<()> {
    validate_https(url, false)?;
    let host = url.host_str().unwrap_or("");
    if matches!(kind, DownloadKind::PackWithoutModrinth) && host == "cdn.modrinth.com" {
        return Err(error(
            "sourceDisabled",
            ui_text!("errors.enableModrinthInSettings"),
        ));
    }
    let common = matches!(
        host,
        "github.com"
            | "raw.githubusercontent.com"
            | "release-assets.githubusercontent.com"
            | "objects.githubusercontent.com"
    );
    let allowed = match kind {
        DownloadKind::Pack | DownloadKind::PackWithoutModrinth => {
            common || matches!(host, "cdn.modrinth.com" | "gitlab.com")
        }
        DownloadKind::ModrinthMirror => allowed_modrinth_mirror(url),
        DownloadKind::CurseforgeFile { mirror } => forge_file(url) && (mirror || host != MCIM_HOST),
        DownloadKind::Runtime => common || host == "api.adoptium.net",
        DownloadKind::BmclApi => host == BMCL_HOST,
        DownloadKind::Environment => matches!(
            host,
            "piston-meta.mojang.com"
                | "piston-data.mojang.com"
                | "launchermeta.mojang.com"
                | "launcher.mojang.com"
                | "resources.download.minecraft.net"
                | "libraries.minecraft.net"
                | "meta.fabricmc.net"
                | "maven.fabricmc.net"
                | "maven.minecraftforge.net"
                | "maven.neoforged.net"
                | "repo.maven.apache.org"
        ),
    };
    if !allowed {
        return Err(error(
            "unsupportedDownloadHost",
            format!(
                ui_text!("errors.unsupportedHostChooseALocalFileWith"),
                host = host
            ),
        ));
    }
    Ok(())
}
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let a = v.octets();
            !v.is_private()
                && !v.is_loopback()
                && !v.is_link_local()
                && !v.is_broadcast()
                && !v.is_documentation()
                && !v.is_multicast()
                && !v.is_unspecified()
                && a[0] != 0
                && a[0] < 224
                && !(a[0] == 100 && (64..128).contains(&a[1]))
                && !(a[0] == 198 && (a[1] == 18 || a[1] == 19))
                && !(a[0] == 192 && a[1] == 0 && a[2] == 0)
        }
        IpAddr::V6(v) => v
            .to_ipv4_mapped()
            .map(|v| public_ip(IpAddr::V4(v)))
            .unwrap_or_else(|| {
                !v.is_loopback()
                    && !v.is_unspecified()
                    && !v.is_unique_local()
                    && !v.is_unicast_link_local()
                    && !v.is_multicast()
                    && v.segments()[0] & 0xe000 == 0x2000
                    && !(v.segments()[0] == 0x2001 && v.segments()[1] == 0xdb8)
            }),
    }
}
