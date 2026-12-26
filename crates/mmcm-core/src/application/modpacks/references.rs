//! 导出只引用可由目标格式表达的同一份文件，绝不按名称或相近版本替换。
use super::{
    archive::ExportSource,
    files,
    planning::{ExactReference, ExportFile, usable_reference},
    session::Job,
};
use crate::{
    adapters::{
        download_transport::{MODRINTH_CDN, allowed_modrinth_mirror},
        modpack::Result,
    },
    application::online::{OnlineService, PackInformation},
    domain::*,
};
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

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
    versions: &[RemoteVersion],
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

const BATCH_SIZE: usize = 32;

fn optional_failure(mode: PackModMode, error: &CommandError) -> bool {
    mode == PackModMode::PreferReferences
        && (crate::application::platform_sources::can_try_next(&error.code)
            || matches!(
                error.code.as_str(),
                "sourceDisabled" | "downloadRestricted" | "sourcesUnavailable" | "invalid"
            ))
}

struct Pending {
    cache_key: String,
    indices: Vec<usize>,
}

fn identifiers(
    info: &PackInformation<'_>,
    platform: ModPlatform,
    pending: &[Pending],
    records: &[ExportFile],
    sources: &BTreeMap<String, ExportSource>,
    job: &Job,
) -> Result<Vec<String>> {
    let files: Vec<_> = pending
        .iter()
        .map(|item| &records[item.indices[0]])
        .collect();
    if platform == ModPlatform::Modrinth {
        return Ok(files
            .iter()
            .map(|f| f.hashes.sha512.clone().expect("已计算摘要"))
            .collect());
    }
    let keys: Vec<_> = files
        .iter()
        .map(|f| {
            format!(
                "fingerprint-v1:{}",
                f.hashes.sha256.as_deref().expect("已计算摘要")
            )
        })
        .collect();
    let mut cached = info.fingerprints(&keys)?;
    let missing: Vec<_> = keys
        .iter()
        .zip(&files)
        .filter(|(key, _)| !cached.contains_key(key.as_str()))
        .collect();
    let computed = super::export::check_files(
        &missing,
        job,
        ui_text!("progress.fingerprintingMods"),
        |(_, f)| &f.path,
        |(key, f)| {
            let fp = crate::application::file_fingerprint::read(
                &sources[&f.id].path,
                f.hashes.sha256.as_deref().expect("已计算摘要"),
                &job.cancel,
            )?;
            Ok((key.to_string(), fp))
        },
    )?;
    info.remember_fingerprints(&computed);
    cached.extend(computed);
    Ok(keys
        .iter()
        .map(|key| cached[key].murmur2.to_string())
        .collect())
}

fn retry_individually(result: &Result<Option<ExactReference>>) -> bool {
    match result {
        Ok(value) => value.is_none(),
        Err(e) => matches!(
            e.code.as_str(),
            "invalid" | "restricted" | "network" | "notFound" | "forbidden"
        ),
    }
}

pub(super) fn resolve(
    info: &PackInformation<'_>,
    format: PackFormat,
    mode: PackModMode,
    records: &mut [ExportFile],
    sources: &BTreeMap<String, ExportSource>,
    job: &Job,
) -> Result<usize> {
    let platform = match format {
        PackFormat::Modrinth => ModPlatform::Modrinth,
        PackFormat::Curseforge => ModPlatform::Curseforge,
    };
    let mut groups = BTreeMap::<String, Vec<usize>>::new();
    let mut total = 0;
    for (index, file) in records.iter().enumerate() {
        if file.is_mod && file.enabled {
            groups
                .entry(file.hashes.sha256.clone().expect("已计算 SHA-256"))
                .or_default()
                .push(index);
            total += 1;
        }
    }
    let mut failures = 0;
    let cancel = &job.cancel;
    let phase = ui_text!("progress.matchingExportMods");
    let mut pending = Vec::new();
    let mut checked = 0;
    // 先查本地，只发送未命中的内容标识，重复文件只查一次。
    for (hash, indices) in groups {
        files::cancelled(cancel)?;
        let file = &records[indices[0]];
        job.export_files(
            ui_text!("progress.checkingModCache"),
            checked,
            total,
            Some(&file.path),
        );
        checked += indices.len();
        let key = key(format, &file.hashes, file.bytes).expect("已计算摘要");
        let cached = info
            .saved_reference(&key)
            .and_then(|source| exact(format, file, source))
            .or_else(|| {
                info.cached_version(&hash, platform)
                    .and_then(|v| find(format, file, &[v]))
            });
        if let Some(reference) = cached {
            for i in indices {
                records[i].references.push(reference.clone());
            }
            continue;
        }
        pending.push(Pending {
            cache_key: key,
            indices,
        });
    }
    if pending.is_empty() {
        return Ok(0);
    }
    let total = pending.iter().map(|item| item.indices.len()).sum::<usize>();
    if let Err(e) = info.check_source(platform) {
        return if optional_failure(mode, &e) {
            Ok(total)
        } else {
            Err(e)
        };
    }
    let ids = identifiers(info, platform, &pending, records, sources, job)?;
    let mut done = 0;
    for (batch, ids) in pending.chunks(BATCH_SIZE).zip(ids.chunks(BATCH_SIZE)) {
        files::cancelled(cancel)?;
        job.export_files(phase, done, total, Some(&records[batch[0].indices[0]].path));
        let result = info.candidates(platform, ids, cancel);
        let mut saved = Vec::new();
        for (
            Pending {
                cache_key: key,
                indices,
            },
            id,
        ) in batch.iter().zip(ids)
        {
            files::cancelled(cancel)?;
            let file = &records[indices[0]];
            let found = match &result {
                Ok(versions) => Ok(find(format, file, versions)),
                Err(e) => Err(e.clone()),
            };
            // 批量接口可能缺项，或镜像只实现了单文件接口。只对未确认的内容按原顺序补查。
            let found = if batch.len() > 1 && retry_individually(&found) {
                job.export_files(phase, done, total, Some(&file.path));
                info.candidates(platform, std::slice::from_ref(id), cancel)
                    .map(|v| find(format, file, &v))
            } else {
                found
            };
            match found {
                Ok(Some(reference)) => {
                    saved.push((key.clone(), reference.source.clone()));
                    for &i in indices {
                        records[i].references.push(reference.clone());
                    }
                }
                Ok(None) => {}
                Err(e) if optional_failure(mode, &e) => failures += indices.len(),
                Err(e) => return Err(e),
            }
            done += indices.len();
            job.export_files(phase, done, total, None);
        }
        info.remember(&saved);
    }
    Ok(failures)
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
