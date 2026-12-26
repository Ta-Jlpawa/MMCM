//! Modrinth v2 的只读适配。
use crate::domain::*;
use reqwest::blocking::Client;
use serde_json::Value;
use std::{
    io::Read,
    path::Path,
    sync::atomic::AtomicBool,
    time::{Duration, Instant},
};

use super::download_transport::{DownloadTransport, MCIM_HOST, MODRINTH_CDN, modrinth_mirror_url};
pub use super::http_identity::USER_AGENT;
use super::remote_budget as budget;
pub use crate::application::mod_provider::{ModProvider, RemoteError, RemoteResult, cancelled};
pub struct Modrinth {
    client: Client,
    budget: budget::Budget,
    mirror: bool,
    #[cfg(feature = "transaction-test-hooks")]
    test_download_origin: Option<String>,
}
impl Modrinth {
    pub fn new() -> RemoteResult<Self> {
        Ok(Self {
            client: Client::builder()
                .user_agent(USER_AGENT)
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(30))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| RemoteError::new("network", e.to_string()))?,
            budget: budget::Budget::default(),
            mirror: false,
            #[cfg(feature = "transaction-test-hooks")]
            test_download_origin: None,
        })
    }
    pub(crate) fn mirror() -> RemoteResult<Self> {
        Ok(Self {
            mirror: true,
            ..Self::new()?
        })
    }
    /// 仅供隔离传输测试，生产构建不允许改写 CDN 地址。
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_transport(origin: String, wait: Duration) -> RemoteResult<Self> {
        let url =
            reqwest::Url::parse(&origin).map_err(|e| RemoteError::new("invalid", e.to_string()))?;
        if url.scheme() != "http" || url.host_str() != Some("127.0.0.1") {
            return Err(RemoteError::new("restricted", "测试仅允许本机 HTTP 地址"));
        }
        Ok(Self {
            client: Client::builder()
                .no_proxy()
                .user_agent(USER_AGENT)
                .timeout(wait)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| RemoteError::new("network", e.to_string()))?,
            budget: budget::Budget::default(),
            mirror: false,
            test_download_origin: Some(origin),
        })
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn test_mirror_transport(origin: String, wait: Duration) -> RemoteResult<Self> {
        Ok(Self {
            mirror: true,
            ..Self::test_transport(origin, wait)?
        })
    }
    fn json(
        &self,
        path: &[&str],
        query: &[(&str, String)],
        cancel: &AtomicBool,
    ) -> RemoteResult<Value> {
        self.request_json(path, query, None, cancel)
    }
    fn request_json(
        &self,
        path: &[&str],
        query: &[(&str, String)],
        body: Option<&Value>,
        cancel: &AtomicBool,
    ) -> RemoteResult<Value> {
        let base = if self.mirror {
            "https://mod.mcimirror.top/modrinth/v2/"
        } else {
            "https://api.modrinth.com/v2/"
        };
        let mut url = reqwest::Url::parse(base).expect("固定 API 地址");
        url.path_segments_mut()
            .expect("固定 API 路径")
            .pop_if_empty()
            .extend(path);
        url.query_pairs_mut()
            .extend_pairs(query.iter().map(|(key, value)| (*key, value.as_str())));
        #[cfg(feature = "transaction-test-hooks")]
        if let Some(origin) = &self.test_download_origin {
            let base = reqwest::Url::parse(origin).expect("测试地址已验证");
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
            // 元数据有严格大小和整体等待预算；不用于较大的 CDN 文件下载。
            let request = match body {
                Some(body) => self.client.post(url.clone()).json(body),
                None => self.client.get(url.clone()),
            };
            let response = request.timeout(Duration::from_secs(30)).send();
            if let Ok(response) = &response {
                self.budget
                    .observe(response.status().as_u16(), response.headers());
            }
            match response {
                Ok(response) if response.status().is_success() => {
                    let mut bytes = Vec::new();
                    let mut response = response.take(8 * 1024 * 1024 + 1);
                    let mut buffer = [0u8; 65536];
                    loop {
                        cancelled(cancel)?;
                        let count = response.read(&mut buffer).map_err(|e| {
                            RemoteError::new(
                                "network",
                                format!(ui_text!("errors.platformResponseInterrupted"), e = e),
                            )
                        })?;
                        if count == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&buffer[..count]);
                    }
                    cancelled(cancel)?;
                    if bytes.len() > 8 * 1024 * 1024 {
                        return Err(RemoteError::new(
                            "invalid",
                            ui_text!("errors.platformResponseTooLarge"),
                        ));
                    }
                    return serde_json::from_slice(&bytes).map_err(|e| {
                        RemoteError::new(
                            "invalid",
                            format!(ui_text!("errors.invalidPlatformData"), e = e),
                        )
                    });
                }
                Ok(response) => {
                    let status = response.status().as_u16();
                    if (status == 429 || status >= 500) && attempt < 2 {
                        let wait = budget::retry_after(response.headers())
                            .unwrap_or(Duration::from_secs(1 << attempt));
                        if wait <= Duration::from_secs(60) {
                            drop(permit);
                            delay(wait, cancel)?;
                            continue;
                        }
                    }
                    return Err(RemoteError::new(
                        if status == 404 {
                            "notFound"
                        } else if status == 429 {
                            "rateLimited"
                        } else if status == 403 {
                            "restricted"
                        } else {
                            "network"
                        },
                        format!(
                            ui_text!("errors.modrinthRequestFailedHTTP"),
                            status = status
                        ),
                    ));
                }
                Err(_) if attempt < 2 => {
                    drop(permit);
                    delay(Duration::from_secs(1 << attempt), cancel)?;
                }
                Err(error) => {
                    return Err(RemoteError::new(
                        "network",
                        format!(ui_text!("errors.cannotConnectToModrinth"), error = error),
                    ));
                }
            }
        }
        Err(RemoteError::new(
            "network",
            ui_text!("errors.platformRequestIncomplete"),
        ))
    }
}
fn delay(duration: Duration, cancel: &AtomicBool) -> RemoteResult<()> {
    let until = Instant::now() + duration;
    while Instant::now() < until {
        cancelled(cancel)?;
        std::thread::sleep(
            Duration::from_millis(50).min(until.saturating_duration_since(Instant::now())),
        );
    }
    cancelled(cancel)
}
fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}
fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
fn parse_version(v: &Value) -> RemoteResult<RemoteVersion> {
    let files = v
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.versionHasNoFiles")))?;
    let result = RemoteVersion {
        platform: Default::default(),
        project_id: text(v, "project_id"),
        version_id: text(v, "id"),
        version: text(v, "version_number"),
        channel: text(v, "version_type"),
        game_versions: strings(v, "game_versions"),
        loaders: strings(v, "loaders"),
        dependencies: v
            .get("dependencies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|d| OnlineDependency {
                platform: Default::default(),
                project_id: d
                    .get("project_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                version_id: d
                    .get("version_id")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                kind: text(d, "dependency_type"),
            })
            .collect(),
        files: files
            .iter()
            .filter(|f| {
                f.get("file_type")
                    .is_none_or(|t| t.is_null() || t.as_str() == Some("unknown"))
            })
            .filter(|f| text(f, "filename").to_ascii_lowercase().ends_with(".jar"))
            .map(|f| RemoteFile {
                checksum: None,
                filename: text(f, "filename"),
                url: text(f, "url"),
                sha512: f
                    .get("hashes")
                    .map(|h| text(h, "sha512"))
                    .unwrap_or_default(),
                size: f.get("size").and_then(Value::as_u64).unwrap_or(0),
                primary: f.get("primary").and_then(Value::as_bool).unwrap_or(false),
            })
            .collect(),
    };
    if result.project_id.is_empty() || result.version_id.is_empty() {
        return Err(RemoteError::new(
            "invalid",
            ui_text!("errors.versionHasNoStableID"),
        ));
    }
    Ok(result)
}
impl ModProvider for Modrinth {
    fn identify(&self, hash: &str, cancel: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>> {
        let algorithm = if hash.len() == 40 { "sha1" } else { "sha512" };
        let value = match self.json(
            &["version_file", hash],
            &[("algorithm", algorithm.into()), ("multiple", "true".into())],
            cancel,
        ) {
            Err(e) if e.code == "notFound" => return Ok(vec![]),
            result => result?,
        };
        let values = if let Some(items) = value.as_array() {
            items.clone()
        } else {
            vec![value]
        };
        let mut matches = Vec::new();
        for mut value in values {
            // 按 CF 固定摘要跨平台查找时，一个版本中的其他附件不属于候选文件。
            if algorithm == "sha1"
                && let Some(files) = value["files"].as_array_mut()
            {
                files.retain(|f| {
                    f["hashes"]["sha1"]
                        .as_str()
                        .is_some_and(|h| h.eq_ignore_ascii_case(hash))
                });
                if files.is_empty() {
                    continue;
                }
            }
            matches.push(parse_version(&value)?);
        }
        Ok(matches)
    }
    fn identify_pack(
        &self,
        hashes: &[String],
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        let body = serde_json::json!({"hashes": hashes, "algorithm":"sha512"});
        let response = self.request_json(&["version_files"], &[], Some(&body), cancel)?;
        // 只接收本批次请求的键。缺项或格式不完整的项由导出流程单独复查。
        Ok(hashes
            .iter()
            .filter_map(|hash| response.get(hash))
            .filter_map(|value| parse_version(value).ok())
            .collect())
    }
    fn versions(
        &self,
        project: &str,
        mc: &str,
        loader: &str,
        cancel: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        let value = self.json(
            &["project", project, "version"],
            &[
                ("game_versions", serde_json::json!([mc]).to_string()),
                ("loaders", serde_json::json!([loader]).to_string()),
                ("include_changelog", "false".into()),
            ],
            cancel,
        )?;
        let items = value
            .as_array()
            .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidVersionList")))?;
        if items.len() > 10000 {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.tooManyVersions"),
            ));
        }
        items.iter().map(parse_version).collect()
    }
    fn version(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<RemoteVersion> {
        parse_version(&self.json(&["version", id], &[], cancel)?)
    }
    fn search(&self, query: &str, cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let value = self.json(
            &["search"],
            &[
                ("query", query.into()),
                ("limit", "20".into()),
                ("facets", r#"[["project_type:mod"]]"#.into()),
            ],
            cancel,
        )?;
        Ok(value
            .get("hits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|v| OnlineProject {
                platform: Default::default(),
                id: text(v, "project_id"),
                title: text(v, "title"),
                description: text(v, "description"),
            })
            .collect())
    }
    fn project(&self, id: &str, cancel: &AtomicBool) -> RemoteResult<OnlineProject> {
        let v = self.json(&["project", id], &[], cancel)?;
        if text(&v, "project_type") != "mod" {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.chooseAModProject"),
            ));
        }
        Ok(OnlineProject {
            platform: Default::default(),
            id: text(&v, "id"),
            title: text(&v, "title"),
            description: text(&v, "description"),
        })
    }
    fn projects(&self, ids: &[String], cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let mut result = vec![];
        for batch in ids.chunks(50) {
            let value = self.json(
                &["projects"],
                &[("ids", serde_json::json!(batch).to_string())],
                cancel,
            )?;
            for v in value
                .as_array()
                .ok_or_else(|| RemoteError::new("invalid", ui_text!("errors.invalidProjectList")))?
            {
                if text(v, "project_type") != "mod" {
                    continue;
                }
                result.push(OnlineProject {
                    platform: Default::default(),
                    id: text(v, "id"),
                    title: text(v, "title"),
                    description: text(v, "description"),
                });
            }
        }
        Ok(result)
    }
    fn download_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        if reference.platform != ModPlatform::Modrinth {
            return Err(RemoteError::new(
                "invalid",
                ui_text!("errors.downloadPlatformDiffersFromFileSource"),
            ));
        }
        self.download(file, target, cancel, progress)
    }
    fn download(
        &self,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        let mut url = reqwest::Url::parse(&file.url)
            .map_err(|_| RemoteError::new("restricted", ui_text!("errors.invalidModrinthURL")))?;
        if self.mirror && url.host_str() != Some(MCIM_HOST) {
            url = modrinth_mirror_url(&url).ok_or_else(|| {
                RemoteError::new(
                    "unavailable",
                    ui_text!("errors.mcimHasNoURLForThisModrinth"),
                )
            })?;
        } else if !self.mirror
            && url.host_str() == Some(MCIM_HOST)
            && url.path().starts_with("/data/")
        {
            url.set_host(Some(MODRINTH_CDN)).expect("固定平台主机");
        }
        let download = RemoteFile {
            url: url.into(),
            ..file.clone()
        };
        DownloadTransport {
            client: &self.client,
            platform: ModPlatform::Modrinth,
            key: None,
            mcim: self.mirror,
            #[cfg(feature = "transaction-test-hooks")]
            test_origin: self.test_download_origin.as_deref(),
        }
        .download(&download, target, cancel, progress)
    }
}
