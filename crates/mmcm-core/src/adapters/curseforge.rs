//! CurseForge 官方和 MCIM 共用文件身份、指纹、分页和分发校验。
use super::{
    download_transport::DownloadTransport, http_identity::USER_AGENT, remote_budget::Budget,
};
use crate::{
    application::{
        mod_provider::*,
        platform_credentials::{CredentialLease, PlatformCredentials},
    },
    domain::*,
};
use reqwest::{Method, blocking::Client};
use serde_json::{Value, json};
use std::{io::Read, path::Path, sync::atomic::AtomicBool, time::Duration};

use super::download_transport::MCIM_HOST;

pub struct CurseForge {
    client: Client,
    credentials: Option<PlatformCredentials>,
    budget: Budget,
    #[cfg(feature = "transaction-test-hooks")]
    origin: Option<String>,
}
impl CurseForge {
    pub fn new(credentials: PlatformCredentials) -> RemoteResult<Self> {
        Self::with_credentials(Some(credentials))
    }
    pub(crate) fn mirror() -> RemoteResult<Self> {
        Self::with_credentials(None)
    }
    fn with_credentials(credentials: Option<PlatformCredentials>) -> RemoteResult<Self> {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| {
                RemoteError::new(
                    "network",
                    ui_text!("errors.couldNotInitializeCurseForgeNetworking"),
                )
            })?;
        Ok(Self {
            client,
            credentials,
            budget: Budget::default(),
            #[cfg(feature = "transaction-test-hooks")]
            origin: None,
        })
    }
    fn name(&self) -> &'static str {
        if self.credentials.is_some() {
            "CurseForge"
        } else {
            "MCIM"
        }
    }
    fn credential(&self) -> RemoteResult<Option<CredentialLease>> {
        self.credentials
            .as_ref()
            .map(PlatformCredentials::acquire)
            .transpose()
    }
    fn prepare_download_url(&self, file: &mut RemoteFile) -> RemoteResult<()> {
        if self.credentials.is_none() {
            let mut url = reqwest::Url::parse(&file.url).map_err(|_| {
                RemoteError::new("restricted", ui_text!("errors.invalidMCIMDownloadURL"))
            })?;
            // MCIM 只镜像 edge 域名，mediafilez 地址由其原始公共 CDN 提供。
            if url.host_str() == Some("edge.forgecdn.net") && url.path().starts_with("/files/") {
                url.set_host(Some(MCIM_HOST)).expect("固定镜像主机");
            }
            file.url = url.into();
        }
        Ok(())
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_transport(
        credentials: PlatformCredentials,
        origin: String,
        wait: Duration,
    ) -> RemoteResult<Self> {
        Self::new(credentials)?.with_test_transport(origin, wait)
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_mirror_transport(origin: String, wait: Duration) -> RemoteResult<Self> {
        Self::mirror()?.with_test_transport(origin, wait)
    }
    #[cfg(feature = "transaction-test-hooks")]
    fn with_test_transport(mut self, origin: String, wait: Duration) -> RemoteResult<Self> {
        let u = reqwest::Url::parse(&origin)
            .map_err(|_| RemoteError::new("invalid", "测试地址无效"))?;
        if u.scheme() != "http" || u.host_str() != Some("127.0.0.1") {
            return Err(RemoteError::new("restricted", "测试仅允许回环地址"));
        }
        self.client = Client::builder()
            .no_proxy()
            .user_agent(USER_AGENT)
            .timeout(wait)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| RemoteError::new("network", "测试客户端不可用"))?;
        self.origin = Some(origin);
        Ok(self)
    }
    fn json(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<Value>,
        cancel: &AtomicBool,
    ) -> RemoteResult<Value> {
        let credential = self.credential()?;
        let base = if credential.is_some() {
            "https://api.curseforge.com/v1/"
        } else {
            "https://mod.mcimirror.top/curseforge/v1/"
        };
        let base = reqwest::Url::parse(base).expect("固定地址");
        let mut url = base
            .join(path)
            .map_err(|_| RemoteError::new("invalid", ui_text!("errors.invalidPlatformPath")))?;
        if url.origin() != base.origin() || !url.path().starts_with(base.path()) {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.invalidPlatformPath"),
            ));
        }
        if !query.is_empty() {
            url.query_pairs_mut()
                .extend_pairs(query.iter().map(|(k, v)| (*k, v.as_str())));
        }
        #[cfg(feature = "transaction-test-hooks")]
        if let Some(origin) = &self.origin {
            let base = reqwest::Url::parse(origin).expect("已验证地址");
            url.set_scheme("http").ok();
            url.set_host(base.host_str()).ok();
            url.set_port(base.port()).ok();
        }
        for attempt in 0..3 {
            cancelled(cancel)?;
            let permit = self.budget.acquire(cancel)?;
            crate::storage::diagnostics::count(&crate::storage::diagnostics::API_REQUESTS, 1);
            if attempt > 0 {
                crate::storage::diagnostics::count(&crate::storage::diagnostics::API_RETRIES, 1);
            }
            let mut request = self
                .client
                .request(method.clone(), url.clone())
                .timeout(Duration::from_secs(30));
            if let Some(credential) = &credential {
                let mut header =
                    reqwest::header::HeaderValue::from_str(credential.key()).map_err(|_| {
                        RemoteError::new(
                            "invalidApiKey",
                            ui_text!("errors.invalidCurseForgeAPIKeyFormat"),
                        )
                    })?;
                header.set_sensitive(true);
                request = request.header("x-api-key", header);
            }
            if let Some(body) = &body {
                request = request.json(body);
            }
            let response = request.send().map_err(|e| {
                RemoteError::new(
                    "network",
                    format!(
                        ui_text!("errors.cannotConnectToCheckYourNetworkAnd"),
                        host = self.name(),
                        reason = e.without_url()
                    ),
                )
            })?;
            let status = response.status().as_u16();
            self.budget.observe(status, response.headers());
            if !response.status().is_success() {
                if (status == 429 || status >= 500) && attempt < 2 {
                    let wait = super::remote_budget::retry_after(response.headers())
                        .unwrap_or(Duration::from_secs(1 << attempt));
                    if wait <= Duration::from_secs(60) {
                        drop(permit);
                        let end = std::time::Instant::now() + wait;
                        while std::time::Instant::now() < end {
                            cancelled(cancel)?;
                            std::thread::sleep(Duration::from_millis(50));
                        }
                        continue;
                    }
                }
                return Err(match status {
                    401 if credential.is_some() => RemoteError::new(
                        "invalidApiKey",
                        ui_text!("errors.curseforgeAuthenticationFailedCheckYourAPIKey"),
                    ),
                    403 if credential.is_some() => RemoteError::new(
                        "forbidden",
                        ui_text!("errors.curseforgeDeniedAccessCheckKeyPermissionsAnd"),
                    ),
                    401 | 403 => RemoteError::new("forbidden", ui_text!("errors.mcimDeniedAccess")),
                    404 => RemoteError::new(
                        "notFound",
                        format!(
                            ui_text!("errors.couldNotFindTheProjectOrFile"),
                            platform = self.name()
                        ),
                    ),
                    429 => RemoteError::new(
                        "rateLimited",
                        format!(
                            ui_text!("errors.rateLimitReachedTryAgainLater"),
                            platform = self.name()
                        ),
                    ),
                    _ => RemoteError::new(
                        "network",
                        format!(
                            ui_text!("errors.requestFailedHTTP"),
                            platform = self.name(),
                            status = status
                        ),
                    ),
                });
            }
            let mut response = response.take(8 * 1024 * 1024 + 1);
            let mut bytes = Vec::new();
            let mut buffer = [0; 65536];
            loop {
                cancelled(cancel)?;
                let n = response.read(&mut buffer).map_err(|_| {
                    RemoteError::new("network", ui_text!("errors.curseforgeResponseInterrupted"))
                })?;
                if n == 0 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..n]);
            }
            cancelled(cancel)?;
            if bytes.len() > 8 * 1024 * 1024 {
                return Err(RemoteError::new(
                    "invalid",
                    ui_text!("errors.curseforgeResponseTooLarge"),
                ));
            }
            return serde_json::from_slice(&bytes).map_err(|_| {
                RemoteError::new(
                    "invalid",
                    ui_text!("errors.invalidCurseForgeResponseFormat"),
                )
            });
        }
        Err(RemoteError::new(
            "network",
            ui_text!("errors.curseforgeRequestFailed"),
        ))
    }
    pub fn validate(&self) -> RemoteResult<PlatformSettingsStatus> {
        let credentials = self.credentials.as_ref().ok_or_else(|| {
            RemoteError::new("invalid", ui_text!("errors.mcimRequiresNoKeyVerification"))
        })?;
        let _lease = credentials.acquire()?;
        let result = self
            .json(Method::GET, "games/432", &[], None, &AtomicBool::new(false))
            .map(|_| ());
        credentials.validated(&result);
        result?;
        Ok(credentials.status())
    }
    fn mod_value(&self, id: &str, c: &AtomicBool) -> RemoteResult<Value> {
        numeric(id)?;
        let v = self.json(Method::GET, &format!("mods/{id}"), &[], None, c)?;
        let v = data(&v)?.clone();
        if v["gameId"].as_u64() != Some(432) || v["classId"].as_u64() != Some(6) {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.chooseAMinecraftModProject"),
            ));
        }
        Ok(v)
    }
    fn available_project(&self, id: &str, c: &AtomicBool) -> RemoteResult<()> {
        let v = self.mod_value(id, c)?;
        if v["allowModDistribution"].as_bool() == Some(false) {
            return Err(RemoteError::new(
                "downloadRestricted",
                ui_text!("errors.thisCurseForgeProjectDisallowsThirdPartyDownloads"),
            ));
        }
        Ok(())
    }
    fn downloadable(
        &self,
        mut version: RemoteVersion,
        c: &AtomicBool,
    ) -> RemoteResult<RemoteVersion> {
        for file in &mut version.files {
            if file.url.is_empty() {
                let value = self.json(
                    Method::GET,
                    &format!(
                        "mods/{}/files/{}/download-url",
                        version.project_id, version.version_id
                    ),
                    &[],
                    None,
                    c,
                )?;
                file.url = value["data"].as_str().unwrap_or_default().into();
            }
            if file.url.is_empty() {
                return Err(RemoteError::new(
                    "downloadRestricted",
                    ui_text!("errors.curseforgeProvidesNoThirdPartyURLFor"),
                ));
            }
        }
        Ok(version)
    }
}
fn numeric(id: &str) -> RemoteResult<()> {
    if id.parse::<u32>().is_ok_and(|n| n > 0) && id.bytes().all(|c| c.is_ascii_digit()) {
        Ok(())
    } else {
        Err(RemoteError::new(
            "invalid",
            ui_text!("errors.invalidCurseForgeID"),
        ))
    }
}
fn data(v: &Value) -> RemoteResult<&Value> {
    v.get("data")
        .filter(|v| !v.is_null())
        .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.curseforgeResponseHasNoData")))
}
fn project(v: &Value) -> RemoteResult<OnlineProject> {
    let id = v["id"]
        .as_u64()
        .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.projectHasNoStableID")))?
        .to_string();
    Ok(OnlineProject {
        platform: ModPlatform::Curseforge,
        id,
        title: v["name"].as_str().unwrap_or_default().into(),
        description: v["summary"].as_str().unwrap_or_default().into(),
    })
}
fn version(v: &Value) -> RemoteResult<RemoteVersion> {
    let id = v["id"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidFileID")))?;
    let project = v["modId"]
        .as_u64()
        .filter(|n| *n > 0)
        .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidProjectID")))?;
    if v["gameId"].as_u64() != Some(432) {
        return Err(RemoteError::new(
            "invalid",
            ui_text!("errors.notAMinecraftFile"),
        ));
    }
    let tags = v["gameVersions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    let loaders = tags
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| matches!(s.as_str(), "fabric" | "forge" | "neoforge"))
        .collect();
    let checksum = v["hashes"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| h["algo"].as_u64() == Some(1))
        .and_then(|h| h["value"].as_str())
        .map(|value| FileChecksum {
            algorithm: ChecksumAlgorithm::Sha1,
            value: value.to_ascii_lowercase(),
        });
    let file = RemoteFile {
        filename: v["fileName"].as_str().unwrap_or_default().into(),
        url: v["downloadUrl"].as_str().unwrap_or_default().into(),
        sha512: String::new(),
        checksum,
        size: v["fileLength"].as_u64().unwrap_or(0),
        primary: true,
    };
    let files = if v["isAvailable"].as_bool() != Some(true)
        || v["isServerPack"].as_bool() == Some(true)
        || !file.filename.to_ascii_lowercase().ends_with(".jar")
    {
        vec![]
    } else {
        vec![file]
    };
    Ok(RemoteVersion {
        platform: ModPlatform::Curseforge,
        project_id: project.to_string(),
        version_id: id.to_string(),
        version: v["displayName"].as_str().unwrap_or_default().into(),
        channel: match v["releaseType"].as_u64() {
            Some(1) => "release",
            Some(2) => "beta",
            Some(3) => "alpha",
            _ => "unknown",
        }
        .into(),
        game_versions: tags
            .into_iter()
            .filter(|s| {
                !matches!(
                    s.to_ascii_lowercase().as_str(),
                    "fabric" | "forge" | "neoforge" | "quilt" | "client" | "server"
                )
            })
            .map(str::to_owned)
            .collect(),
        loaders,
        dependencies: v["dependencies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| OnlineDependency {
                platform: ModPlatform::Curseforge,
                project_id: d["modId"].as_u64().map(|n| n.to_string()),
                version_id: None,
                kind: match d["relationType"].as_u64() {
                    Some(3) => "required",
                    Some(2) => "optional",
                    _ => "other",
                }
                .into(),
            })
            .collect(),
        files,
    })
}
impl ModProvider for CurseForge {
    fn pack_file(&self, reference: &FileRef, cancel: &AtomicBool) -> RemoteResult<FixedPackFile> {
        if reference.platform != ModPlatform::Curseforge {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.modpackPlatformMismatch"),
            ));
        }
        numeric(&reference.project_id)?;
        numeric(&reference.file_id)?;
        let _credential = self.credential()?;
        let project = self.json(
            Method::GET,
            &format!("mods/{}", reference.project_id),
            &[],
            None,
            cancel,
        )?;
        let project = data(&project)?;
        if project["gameId"].as_u64() != Some(432)
            || project["id"].as_u64().map(|n| n.to_string()).as_deref()
                != Some(&reference.project_id)
        {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.modpackReferenceDoesNotMatchTheRequested"),
            ));
        }
        let kind = match project["classId"].as_u64() {
            Some(6) => PackContentKind::Mod,
            Some(12) => PackContentKind::ResourcePack,
            Some(6552) => PackContentKind::ShaderPack,
            _ => {
                return Err(RemoteError::new(
                    "unsupportedPackReference",
                    ui_text!("errors.unsupportedCurseForgeContentCategory"),
                ));
            }
        };
        let redistribution = project["allowModDistribution"].as_bool();
        let mut resolved = FixedPackFile {
            reference: reference.clone(),
            project_name: project["name"]
                .as_str()
                .unwrap_or(&reference.project_id)
                .into(),
            kind,
            file: None,
            unavailable: None,
            redistribution,
        };
        let response = match self.json(
            Method::GET,
            &format!("mods/{}/files/{}", reference.project_id, reference.file_id),
            &[],
            None,
            cancel,
        ) {
            Ok(value) => value,
            Err(e) if e.code == "notFound" => {
                resolved.unavailable = Some(RemoteError::new(
                    "fileNotFound",
                    ui_text!("errors.curseforgeFileNotFound"),
                ));
                return Ok(resolved);
            }
            Err(e) => return Err(e),
        };
        let value = data(&response)?;
        if value["id"].as_u64().map(|n| n.to_string()).as_deref() != Some(&reference.file_id)
            || value["modId"].as_u64().map(|n| n.to_string()).as_deref()
                != Some(&reference.project_id)
            || value["gameId"].as_u64() != Some(432)
        {
            return Err(RemoteError::new(
                "integrity",
                ui_text!("errors.curseforgeReturnedADifferentProjectOrFile"),
            ));
        }
        let filename = value["fileName"]
            .as_str()
            .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.pinnedFileHasNoName")))?;
        let normalized =
            super::modpack::relative(filename).map_err(|e| RemoteError::new(&e.code, e.message))?;
        if normalized != filename || normalized.contains('/') {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.pinnedFileNameCannotContainAPath"),
            ));
        }
        let extension = if kind == PackContentKind::Mod {
            ".jar"
        } else {
            ".zip"
        };
        if !filename.to_ascii_lowercase().ends_with(extension) {
            return Err(RemoteError::new(
                "unsupportedPackReference",
                ui_text!("errors.pinnedFileTypeDoesNotMatchProject"),
            ));
        }
        let hash = value["hashes"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|h| h["algo"].as_u64() == Some(1))
            .and_then(|h| h["value"].as_str())
            .filter(|h| super::modpack::valid_hash(h, 40))
            .ok_or_else(|| {
                RemoteError::new(
                    "integrity",
                    ui_text!("errors.pinnedCurseForgeFileLacksAValidSHA"),
                )
            })?;
        let size = value["fileLength"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= super::modpack::MAX_FILE)
            .ok_or_else(|| {
                RemoteError::new(
                    "restricted",
                    ui_text!("errors.pinnedFileExceedsModpackSizeLimit"),
                )
            })?;
        resolved.file = Some(RemoteFile {
            filename: filename.into(),
            url: value["downloadUrl"].as_str().unwrap_or_default().into(),
            sha512: String::new(),
            checksum: Some(FileChecksum {
                algorithm: ChecksumAlgorithm::Sha1,
                value: hash.into(),
            }),
            size,
            primary: true,
        });
        if value["isServerPack"].as_bool() == Some(true) {
            return Err(RemoteError::new(
                "unsupportedPackReference",
                ui_text!("errors.cannotInstallAServerOnlyFileOn"),
            ));
        }
        if value["isAvailable"].as_bool() != Some(true) {
            resolved.unavailable = Some(RemoteError::new(
                "fileNotFound",
                ui_text!("errors.curseforgeFileNoLongerAvailable"),
            ));
        } else if redistribution == Some(false) {
            resolved.unavailable = Some(RemoteError::new(
                "downloadRestricted",
                ui_text!("errors.projectDisallowsThirdPartyDownloads"),
            ));
        }
        // 此阶段只识别元数据；被 overrides 覆盖的引用不需要请求下载地址。
        Ok(resolved)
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
        let credential = self.credential()?;
        let resolved = self.pack_file(reference, cancel)?;
        if let Some(error) = resolved.unavailable {
            return Err(error);
        }
        let mut fresh = resolved.file.ok_or_else(|| {
            RemoteError::new("fileNotFound", ui_text!("errors.platformFileNotFound"))
        })?;
        if !fresh
            .digest()
            .value
            .eq_ignore_ascii_case(&file.digest().value)
            || fresh.size != file.size
            || fresh.filename != file.filename
        {
            return Err(RemoteError::new(
                "stalePlan",
                ui_text!("errors.fileDetailsChangedCheckAgain"),
            ));
        }
        if fresh.url.is_empty() {
            let response = self.json(
                Method::GET,
                &format!(
                    "mods/{}/files/{}/download-url",
                    reference.project_id, reference.file_id
                ),
                &[],
                None,
                cancel,
            )?;
            fresh.url = response["data"].as_str().unwrap_or_default().into();
        }
        if fresh.url.is_empty() {
            return Err(RemoteError::new(
                "downloadRestricted",
                ui_text!("errors.noOfficialDownloadURLForThisPinned"),
            ));
        }
        self.prepare_download_url(&mut fresh)?;
        let transport = DownloadTransport {
            client: &self.client,
            platform: ModPlatform::Curseforge,
            key: credential.as_ref().map(CredentialLease::key),
            mcim: self.credentials.is_none(),
            #[cfg(feature = "transaction-test-hooks")]
            test_origin: self.origin.as_deref(),
        };
        let expected = PackHashes {
            sha1: Some(fresh.digest().value),
            ..Default::default()
        };
        if let Some(budget) = budget {
            return transport
                .download_pack_mod(&fresh, &expected, target, budget, cancel, progress);
        }
        transport.download_pack(&fresh, target, cancel, progress)?;
        if let Err(error) =
            crate::application::modpacks::files::verify(target, &expected, Some(fresh.size), cancel)
        {
            if std::fs::remove_file(target).is_err() {
                return Err(RemoteError::new(
                    "cleanupFailed",
                    format!(
                        ui_text!("errors.verificationFailedAndCouldNotBeRemoved"),
                        path = target.display()
                    ),
                ));
            }
            return Err(RemoteError::new(&error.code, error.message));
        }
        Ok(())
    }
    fn ensure_available(&self) -> RemoteResult<()> {
        self.credential().map(|_| ())
    }
    fn identify(&self, fingerprint: &str, c: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>> {
        let fingerprint = fingerprint
            .parse::<u32>()
            .map_err(|_| RemoteError::new("invalid", ui_text!("errors.invalidFingerprint")))?;
        let v = self.json(
            Method::POST,
            "fingerprints/432",
            &[],
            Some(json!({"fingerprints":[fingerprint]})),
            c,
        )?;
        let d = data(&v)?;
        if d["isCacheBuilt"].as_bool() != Some(true) {
            return Err(RemoteError::new(
                "retryLater",
                ui_text!("errors.curseforgeFingerprintIndexNotReady"),
            ));
        }
        d["exactMatches"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|m| version(&m["file"]))
            .collect()
    }
    fn project(&self, id: &str, c: &AtomicBool) -> RemoteResult<OnlineProject> {
        project(&self.mod_value(id, c)?)
    }
    fn projects(&self, ids: &[String], c: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let mut result = vec![];
        for batch in ids.chunks(50) {
            let ids = batch
                .iter()
                .map(|id| {
                    numeric(id)?;
                    Ok(id.parse::<u32>().expect("已验证标识"))
                })
                .collect::<RemoteResult<Vec<_>>>()?;
            let response = self.json(Method::POST, "mods", &[], Some(json!({"modIds":ids})), c)?;
            for item in data(&response)?
                .as_array()
                .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidProjectList")))?
            {
                if item["gameId"].as_u64() == Some(432) && item["classId"].as_u64() == Some(6) {
                    result.push(project(item)?);
                }
            }
        }
        Ok(result)
    }
    fn search(&self, q: &str, c: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let v = self.json(
            Method::GET,
            "mods/search",
            &[
                ("gameId", "432".into()),
                ("classId", "6".into()),
                ("searchFilter", q.into()),
                ("pageSize", "20".into()),
            ],
            None,
            c,
        )?;
        data(&v)?
            .as_array()
            .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidSearchResults")))?
            .iter()
            .filter(|p| p["gameId"].as_u64() == Some(432) && p["classId"].as_u64() == Some(6))
            .map(project)
            .collect()
    }
    fn versions(
        &self,
        id: &str,
        mc: &str,
        loader: &str,
        c: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        numeric(id)?;
        self.available_project(id, c)?;
        let loader = match loader {
            "forge" => "1",
            "fabric" => "4",
            "neoforge" => "6",
            _ => {
                return Err(RemoteError::new(
                    "invalid",
                    ui_text!("errors.unsupportedLoader"),
                ));
            }
        };
        let mut result = vec![];
        let mut index = 0;
        let mut total = 1;
        while index < total {
            if index >= 10000 {
                return Err(RemoteError::new(
                    "restricted",
                    ui_text!("errors.curseforgePaginationLimitExceededFileListIs"),
                ));
            }
            let v = self.json(
                Method::GET,
                &format!("mods/{id}/files"),
                &[
                    ("gameVersion", mc.into()),
                    ("modLoaderType", loader.into()),
                    ("index", index.to_string()),
                    ("pageSize", "50".into()),
                ],
                None,
                c,
            )?;
            let items = data(&v)?
                .as_array()
                .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidFileList")))?;
            total = v["pagination"]["totalCount"]
                .as_u64()
                .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidPagination")))?;
            if items.is_empty() && index < total {
                return Err(RemoteError::new(
                    "invalid",
                    ui_text!("errors.incompletePaginationFromPlatform"),
                ));
            }
            for item in items {
                let file = version(item)?;
                if file.project_id != id {
                    return Err(RemoteError::new(
                        "invalid",
                        ui_text!("errors.fileProjectMismatch"),
                    ));
                }
                if !file.files.is_empty() {
                    result.push(file);
                }
            }
            index += items.len() as u64;
        }
        // 下载地址在实际选定后补齐，不为每个历史版本额外发请求。
        Ok(result)
    }
    fn version(&self, id: &str, c: &AtomicBool) -> RemoteResult<RemoteVersion> {
        numeric(id)?;
        let v = self.json(
            Method::POST,
            "mods/files",
            &[],
            Some(json!({"fileIds":[id.parse::<u32>().expect("已验证标识")]})),
            c,
        )?;
        let items = data(&v)?
            .as_array()
            .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidFileResponse")))?;
        let file = items
            .iter()
            .find(|f| f["id"].as_u64().map(|n| n.to_string()).as_deref() == Some(id))
            .ok_or_else(|| {
                RemoteError::new("notFound", ui_text!("errors.curseforgeFileNotFoundDetail"))
            })?;
        let v = version(file)?;
        self.available_project(&v.project_id, c)?;
        Ok(v)
    }
    fn download(
        &self,
        file: &RemoteFile,
        target: &Path,
        c: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        let credential = self.credential()?;
        let mut file = file.clone();
        self.prepare_download_url(&mut file)?;
        DownloadTransport {
            client: &self.client,
            platform: ModPlatform::Curseforge,
            key: credential.as_ref().map(CredentialLease::key),
            mcim: self.credentials.is_none(),
            #[cfg(feature = "transaction-test-hooks")]
            test_origin: self.origin.as_deref(),
        }
        .download(&file, target, c, progress)
    }
    fn download_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        c: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        if reference.platform != ModPlatform::Curseforge {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.downloadPlatformDiffersFromFileSource"),
            ));
        }
        let _lease = self.credential()?;
        let version = self.version(&reference.file_id, c)?;
        if version.project_id != reference.project_id {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.downloadDoesNotMatchRequestedProject"),
            ));
        }
        let version = self.downloadable(version, c)?;
        let fresh = version.files.first().ok_or_else(|| {
            RemoteError::new(
                "downloadRestricted",
                ui_text!("errors.cannotDownloadThisCurseForgeFile"),
            )
        })?;
        if fresh.digest().value != file.digest().value
            || fresh.size != file.size
            || fresh.filename != file.filename
        {
            return Err(RemoteError::new(
                "stalePlan",
                ui_text!("errors.fileDetailsChangedSearchAgain"),
            ));
        }
        self.download(fresh, target, c, progress)
    }
}
