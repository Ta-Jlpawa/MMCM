//! 导出只引用可由目标格式表达的同一份文件，绝不按名称或相近版本替换。
use super::planning::{ExactReference, ExportFile, usable_reference};
use crate::{
    adapters::{
        download_transport::{MODRINTH_CDN, allowed_modrinth_mirror},
        modpack::Result,
    },
    application::online::{OnlineService, PackInformation},
    domain::*,
};
use std::{path::Path, sync::atomic::AtomicBool};

fn key(format: PackFormat, hashes: &PackHashes, size: u64) -> Option<String> {
    let (name, hash) = match format {
        PackFormat::Modrinth => ("mr", hashes.sha512.as_ref()?),
        PackFormat::Curseforge => ("cf", hashes.sha1.as_ref()?),
    };
    Some(format!(
        "pack-ref-v1:{name}:{}:{size}",
        hash.to_ascii_lowercase()
    ))
}

// 镜像只用于本机下载。清单不要携带临时签名、凭据或特定启动器的镜像地址。
fn public_url(raw: &str) -> Option<String> {
    let mut url = reqwest::Url::parse(raw).ok()?;
    if allowed_modrinth_mirror(&url) {
        url.set_host(Some(MODRINTH_CDN)).ok()?;
    }
    if url.query().is_some()
        || url.fragment().is_some()
        || !matches!(
            url.host_str(),
            Some("cdn.modrinth.com" | "github.com" | "raw.githubusercontent.com" | "gitlab.com")
        )
    {
        return None;
    }
    super::http::validate_url(&url, super::http::DownloadKind::Pack).ok()?;
    Some(url.into())
}

fn exact(format: PackFormat, file: &ExportFile, source: PackFileSource) -> Option<ExactReference> {
    if let PackFileSource::Public { urls, .. } = &source
        && !urls.iter().all(|s| public_url(s).as_ref() == Some(s))
    {
        return None;
    }
    let reference = ExactReference {
        source,
        bytes: file.bytes,
        hashes: file.hashes.clone(),
    };
    usable_reference(format, &reference, file).then_some(reference)
}

fn find(
    format: PackFormat,
    file: &ExportFile,
    versions: Vec<RemoteVersion>,
) -> Option<ExactReference> {
    let mut urls = vec![];
    for version in versions {
        for candidate in &version.files {
            if candidate.size != file.bytes {
                continue;
            }
            let digest = candidate.digest();
            match (format, version.platform, digest.algorithm) {
                (PackFormat::Curseforge, ModPlatform::Curseforge, ChecksumAlgorithm::Sha1)
                    if file
                        .hashes
                        .sha1
                        .as_ref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(&digest.value)) =>
                {
                    if let Some(reference) = exact(
                        format,
                        file,
                        PackFileSource::Platform {
                            reference: version.reference(),
                        },
                    ) {
                        return Some(reference);
                    }
                }
                (PackFormat::Modrinth, ModPlatform::Modrinth, ChecksumAlgorithm::Sha512)
                    if file
                        .hashes
                        .sha512
                        .as_ref()
                        .is_some_and(|h| h.eq_ignore_ascii_case(&digest.value)) =>
                {
                    if let Some(url) = public_url(&candidate.url)
                        && urls.len() < 16
                        && !urls.contains(&url)
                    {
                        urls.push(url);
                    }
                }
                _ => {}
            }
        }
    }
    exact(
        format,
        file,
        PackFileSource::Public {
            urls,
            hashes: file.hashes.clone(),
        },
    )
}

pub(super) fn lookup(
    info: &PackInformation<'_>,
    format: PackFormat,
    file: &ExportFile,
    path: &Path,
    cancel: &AtomicBool,
) -> Result<Option<ExactReference>> {
    let platform = match format {
        PackFormat::Modrinth => ModPlatform::Modrinth,
        PackFormat::Curseforge => ModPlatform::Curseforge,
    };
    let key = key(format, &file.hashes, file.bytes).expect("已计算摘要");
    if let Some(source) = info.saved_reference(&key)
        && let Some(reference) = exact(format, file, source)
    {
        return Ok(Some(reference));
    }
    let hash = file.hashes.sha256.as_deref().expect("已计算 SHA-256");
    if let Some(version) = info.cached_version(hash, platform)
        && let Some(reference) = find(format, file, vec![version])
    {
        return Ok(Some(reference));
    }
    let candidates = info.candidates(&file.hashes, path, platform, cancel)?;
    let reference = find(format, file, candidates);
    if let Some(found) = &reference {
        info.remember(&[(key, found.source.clone())]);
    }
    Ok(reference)
}

pub(super) fn imported(
    file: &PackFile,
    hashes: &PackHashes,
    downloaded: Option<(String, PackHashes)>,
    resolved: bool,
) -> Option<(String, PackFileSource)> {
    let size = file.size?;
    if let Some((url, hashes)) = downloaded {
        return Some((
            key(PackFormat::Modrinth, &hashes, size)?,
            PackFileSource::Public {
                urls: vec![public_url(&url)?],
                hashes,
            },
        ));
    }
    if resolved && matches!(file.source, PackFileSource::Platform { .. }) {
        return Some((
            key(PackFormat::Curseforge, hashes, size)?,
            file.source.clone(),
        ));
    }
    None
}

pub(super) fn alternate_mod(
    service: &OnlineService,
    file: &PackFile,
    hashes: &PackHashes,
    cancel: &AtomicBool,
) -> Result<Option<PackFile>> {
    let Some(hash) = hashes
        .sha1
        .as_deref()
        .filter(|h| crate::adapters::modpack::valid_hash(h, 40))
    else {
        return Ok(None);
    };
    let versions = match service.modrinth_alternatives(hash, cancel) {
        Ok(versions) => versions,
        Err(e) if e.code == "cancelled" => return Err(e),
        Err(_) => return Ok(None),
    };
    for candidate in versions
        .into_iter()
        .filter(|v| v.platform == ModPlatform::Modrinth)
        .flat_map(|v| v.files)
    {
        if Some(candidate.size) != file.size
            || !crate::adapters::modpack::valid_hash(&candidate.sha512, 128)
        {
            continue;
        }
        if let Some(url) = public_url(&candidate.url) {
            let mut other = file.clone();
            other.source = PackFileSource::Public {
                urls: vec![url],
                hashes: PackHashes {
                    sha512: Some(candidate.sha512),
                    ..hashes.clone()
                },
            };
            return Ok(Some(other));
        }
    }
    Ok(None)
}
