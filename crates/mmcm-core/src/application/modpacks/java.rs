//! 有界 Java 探测与用户确认后的 Temurin 归档安装，不改变系统配置。
use super::{
    files,
    http::{DownloadKind, DownloadSpec, PackHttp},
    process::{self, ProcessRequest},
    session::Job,
};
use crate::{
    adapters::modpack::{MAX_ENTRIES, MAX_EXPANDED, MAX_FILE, Result, error, relative},
    domain::{JavaDownloadOffer, PackHashes},
};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
#[derive(Clone)]
pub struct RuntimeOffer {
    pub public: JavaDownloadOffer,
    pub url: String,
    pub hashes: PackHashes,
}
pub struct JavaManager {
    pub data: PathBuf,
    pub http: PackHttp,
}
impl JavaManager {
    pub fn find(
        &self,
        major: u32,
        explicit: Option<&Path>,
        work: &Path,
        cancel: &AtomicBool,
    ) -> Result<Option<PathBuf>> {
        if !matches!(major, 17 | 21 | 25) {
            return Err(error(
                "unsupportedEnvironment",
                format!(ui_text!("errors.javaUnsupported"), major = major),
            ));
        }
        fs::create_dir_all(work)?;
        if let Some(path) = explicit {
            let path = fs::canonicalize(path)?;
            if self.probe(&path, major, work, cancel)? {
                return Ok(Some(path));
            }
            return Err(error(
                "javaMismatch",
                format!(ui_text!("errors.chooseJavaX64"), major = major),
            ));
        }
        let mut candidates = BTreeSet::new();
        if let Some(home) = std::env::var_os("JAVA_HOME") {
            candidates.insert(PathBuf::from(home).join("bin/java.exe"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path) {
                candidates.insert(dir.join("java.exe"));
            }
        }
        let managed = self.data.join("runtimes/temurin");
        if managed.is_dir() {
            for entry in fs::read_dir(&managed)?.take(128) {
                files::cancelled(cancel)?;
                let entry = entry?;
                if !entry.file_name().to_string_lossy().starts_with('.')
                    && entry.path().is_dir()
                    && let Ok(path) = verified_runtime(&entry.path(), major, None, cancel)
                {
                    return Ok(Some(path));
                }
            }
        }
        for root in [
            PathBuf::from("C:/Program Files/Java"),
            PathBuf::from("C:/Program Files/Eclipse Adoptium"),
            PathBuf::from("C:/Program Files/Microsoft"),
        ] {
            if !root.is_dir() {
                continue;
            }
            for entry in fs::read_dir(root)?.take(128).flatten() {
                let path = entry.path();
                candidates.insert(path.join("bin/java.exe"));
                if path.is_dir() {
                    for child in fs::read_dir(path)?.take(16).flatten() {
                        candidates.insert(child.path().join("bin/java.exe"));
                    }
                }
            }
        }
        for path in candidates.into_iter().take(256) {
            files::cancelled(cancel)?;
            if path.is_file() {
                let path = fs::canonicalize(path)?;
                if self.probe(&path, major, work, cancel).unwrap_or(false) {
                    return Ok(Some(path));
                }
            }
        }
        Ok(None)
    }
    fn probe(&self, path: &Path, major: u32, work: &Path, cancel: &AtomicBool) -> Result<bool> {
        let log = work.join("java-probe.log");
        let args = vec!["-XshowSettings:properties".into(), "-version".into()];
        process::run(
            ProcessRequest {
                executable: path,
                arguments: &args,
                directory: work,
                log: &log,
                timeout: Duration::from_secs(10),
            },
            cancel,
        )?;
        let mut bytes = vec![];
        files::open(&log)?
            .take(1024 * 1024)
            .read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        let property = |name: &str| {
            text.lines()
                .find_map(|line| line.trim().strip_prefix(name).map(str::trim))
        };
        let version = property("java.version =")
            .and_then(|v| v.split(['.', '-', '+']).next())
            .and_then(|n| n.parse::<u32>().ok());
        Ok(version == Some(major)
            && property("os.arch =").is_some_and(|v| matches!(v, "amd64" | "x86_64")))
    }
    pub fn offer(&self, major: u32, cancel: &AtomicBool) -> Result<RuntimeOffer> {
        if !matches!(major, 17 | 21 | 25) {
            return Err(error(
                "unsupportedEnvironment",
                ui_text!("errors.unsupportedJavaVersion"),
            ));
        }
        let value=self.http.json(&format!("https://api.adoptium.net/v3/assets/latest/{major}/hotspot?architecture=x64&image_type=jdk&os=windows&vendor=eclipse"),DownloadKind::Runtime,cancel)?;
        let release = value
            .as_array()
            .and_then(|a| {
                a.iter().find(|v| {
                    v["version"]["major"].as_u64() == Some(major as u64)
                        && v["binary"]["architecture"].as_str() == Some("x64")
                        && v["binary"]["os"].as_str() == Some("windows")
                        && v["binary"]["image_type"].as_str() == Some("jdk")
                })
            })
            .ok_or_else(|| {
                error(
                    "runtimeUnavailable",
                    ui_text!("errors.noOfficialWindowsX64JavaZIPAvailable"),
                )
            })?;
        let name = release["release_name"].as_str().ok_or_else(|| {
            error(
                "invalidMetadata",
                ui_text!("errors.missingJavaReleaseVersion"),
            )
        })?;
        relative(name)?;
        if name.contains('/') {
            return Err(error(
                "invalidMetadata",
                ui_text!("errors.invalidJavaReleaseName"),
            ));
        }
        let p = &release["binary"]["package"];
        let url = p["link"]
            .as_str()
            .filter(|s| s.ends_with(".zip"))
            .ok_or_else(|| {
                error(
                    "runtimeUnavailable",
                    ui_text!("errors.javaDistributionIsNotAPortableZIP"),
                )
            })?;
        let hash = p["checksum"]
            .as_str()
            .filter(|s| crate::adapters::modpack::valid_hash(s, 64))
            .ok_or_else(|| error("invalidMetadata", ui_text!("errors.javaReleaseLacksSHA256")))?;
        let bytes = p["size"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= MAX_FILE)
            .ok_or_else(|| error("invalidMetadata", ui_text!("errors.invalidJavaReleaseSize")))?;
        Ok(RuntimeOffer {
            public: JavaDownloadOffer {
                major,
                release: name.into(),
                source: url.into(),
                destination: self
                    .data
                    .join("runtimes/temurin")
                    .join(format!("{name}-x64"))
                    .display()
                    .to_string(),
                bytes,
            },
            url: url.into(),
            hashes: PackHashes {
                sha256: Some(hash.into()),
                ..Default::default()
            },
        })
    }
    pub fn install(
        &self,
        offer: &RuntimeOffer,
        work: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf> {
        self.install_runtime(offer, work, cancel, |spec, archive| {
            self.http.download(spec, archive, cancel, progress)
        })
    }

    pub(super) fn install_for_import(
        &self,
        offer: &RuntimeOffer,
        work: &Path,
        job: &Job,
    ) -> Result<PathBuf> {
        self.install_runtime(offer, work, &job.cancel, |spec, archive| {
            self.http
                .download_for_import(spec, ui_text!("errors.managedJava"), archive, job)?;
            job.phase(
                crate::domain::PackState::Installing,
                ui_text!("progress.verifyingAndInstallingManagedJava"),
            );
            Ok(())
        })
    }

    fn install_runtime(
        &self,
        offer: &RuntimeOffer,
        work: &Path,
        cancel: &AtomicBool,
        download: impl FnOnce(DownloadSpec<'_>, &Path) -> Result<()>,
    ) -> Result<PathBuf> {
        let root = self.data.join("runtimes/temurin");
        fs::create_dir_all(&root)?;
        let _root_guard = crate::storage::platform::directory_guard(&root)
            .map_err(|e| error("packPath", e.to_string()))?;
        let destination = PathBuf::from(&offer.public.destination);
        if destination.parent() != Some(root.as_path()) {
            return Err(error("packPath", ui_text!("errors.invalidJavaDestination")));
        }
        if destination.exists() {
            return verified_runtime(
                &destination,
                offer.public.major,
                offer.hashes.sha256.as_deref(),
                cancel,
            );
        }
        let temp = tempfile::Builder::new()
            .prefix(".mmcm-runtime-")
            .tempdir_in(&root)?;
        let archive = temp.path().join("runtime.zip");
        download(
            DownloadSpec {
                url: &offer.url,
                kind: DownloadKind::Runtime,
                hashes: &offer.hashes,
                size: Some(offer.public.bytes),
            },
            &archive,
        )?;
        let content = temp.path().join("content");
        fs::create_dir(&content)?;
        extract_zip(&archive, &content, cancel)?;
        let java = runtime_java(&content)?;
        if !self.probe(&java, offer.public.major, work, cancel)? {
            return Err(error(
                "integrity",
                ui_text!("errors.javaVersionOrArchitectureMismatch"),
            ));
        }
        let relative_java = java
            .strip_prefix(&content)
            .map_err(|_| error("packPath", ui_text!("errors.javaPathOutOfBounds")))?
            .to_owned();
        files::cancelled(cancel)?;
        let receipt =
            RuntimeReceipt {
                major: offer.public.major,
                archive_sha256: offer.hashes.sha256.clone().ok_or_else(|| {
                    error("integrity", ui_text!("errors.javaArchiveDigestMissing"))
                })?,
                java: relative_java.to_string_lossy().replace('\\', "/"),
                files: files::inventory(&content, cancel)?,
            };
        let receipt_bytes = serde_json::to_vec(&receipt).map_err(|_| {
            error(
                "internal",
                ui_text!("errors.cannotSaveRuntimeVerificationRecord"),
            )
        })?;
        let mut receipt_file = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(content.join(RECEIPT))?;
        receipt_file.write_all(&receipt_bytes)?;
        receipt_file.sync_all()?;
        drop(receipt_file);
        crate::storage::platform::install_new(&destination, &content)?;
        Ok(destination.join(relative_java))
    }
}
const RECEIPT: &str = ".mmcm-runtime-receipt.json";
#[derive(serde::Serialize, serde::Deserialize)]
struct RuntimeReceipt {
    major: u32,
    archive_sha256: String,
    java: String,
    files: Vec<(String, PackHashes, u64)>,
}
fn verified_runtime(
    root: &Path,
    major: u32,
    archive: Option<&str>,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    let _guard = crate::storage::platform::directory_guard(root)?;
    let mut data = vec![];
    files::open(&root.join(RECEIPT))?
        .take(crate::adapters::modpack::MAX_MANIFEST + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > crate::adapters::modpack::MAX_MANIFEST {
        return Err(error(
            "runtimeConflict",
            ui_text!("errors.runtimeVerificationRecordTooLarge"),
        ));
    }
    let receipt: RuntimeReceipt = serde_json::from_slice(&data).map_err(|_| {
        error(
            "runtimeConflict",
            ui_text!("errors.missingOrInvalidJavaVerificationRecord"),
        )
    })?;
    if receipt.major != major || archive.is_some_and(|hash| hash != receipt.archive_sha256) {
        return Err(error(
            "runtimeConflict",
            ui_text!("errors.managedJavaDiffersFromSelectedRelease"),
        ));
    }
    let mut actual = files::inventory(root, cancel)?;
    actual.retain(|f| f.0 != RECEIPT);
    if actual.len() != receipt.files.len()
        || actual
            .iter()
            .zip(&receipt.files)
            .any(|(a, e)| a.0 != e.0 || a.2 != e.2 || !files::matches(&a.1, &e.1))
    {
        return Err(error(
            "runtimeConflict",
            ui_text!("errors.managedJavaFilesChangedReinstallRuntime"),
        ));
    }
    let path = files::child(root, &receipt.java)?;
    if !actual.iter().any(|f| f.0 == receipt.java) {
        return Err(error(
            "runtimeConflict",
            ui_text!("errors.javaEntryNotCoveredByVerification"),
        ));
    }
    Ok(path)
}
fn runtime_java(root: &Path) -> Result<PathBuf> {
    let direct = root.join("bin/java.exe");
    if direct.is_file() {
        return Ok(direct);
    }
    let mut paths = vec![];
    for entry in fs::read_dir(root)?.take(128) {
        let entry = entry?;
        let path = entry.path().join("bin/java.exe");
        if path.is_file() {
            paths.push(path)
        }
    }
    if paths.len() != 1 {
        return Err(error(
            "invalidMetadata",
            ui_text!("errors.noUniqueExecutableInJavaArchive"),
        ));
    }
    Ok(paths.remove(0))
}
pub fn extract_zip(archive: &Path, target: &Path, cancel: &AtomicBool) -> Result<()> {
    let mut zip = zip::ZipArchive::new(files::open(archive)?)
        .map_err(|_| error("integrity", ui_text!("errors.corruptArchive")))?;
    if zip.len() > MAX_ENTRIES {
        return Err(error(
            "packBudget",
            ui_text!("errors.tooManyArchiveEntriesDetail"),
        ));
    }
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        files::cancelled(cancel)?;
        let mut entry = zip
            .by_index(index)
            .map_err(|_| error("integrity", ui_text!("errors.unreadableArchiveEntry")))?;
        let name = relative(
            entry
                .name()
                .map_err(|_| error("packPath", ui_text!("errors.invalidFileName")))?
                .trim_end_matches('/'),
        )?;
        if !seen.insert(name.to_lowercase()) {
            return Err(error(
                "packCollision",
                ui_text!("errors.duplicateArchivePaths"),
            ));
        }
        let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
        if !matches!(mode, 0 | 0o100000 | 0o040000) {
            return Err(error(
                "packPath",
                ui_text!("errors.archiveContainsLinksOrSpecialFiles"),
            ));
        }
        if entry.is_dir() {
            continue;
        }
        let size = entry.size();
        total = total
            .checked_add(size)
            .ok_or_else(|| error("packBudget", ui_text!("errors.extractedSizeOverflow")))?;
        if size > MAX_FILE || total > MAX_EXPANDED {
            return Err(error(
                "packBudget",
                ui_text!("errors.archiveExceedsExtractionLimit"),
            ));
        }
        let _guards = files::mkdir_parents(target, &name)?;
        let mut output = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(files::child(target, &name)?)?;
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut count = 0;
        loop {
            files::cancelled(cancel)?;
            let n = entry
                .read(&mut buffer)
                .map_err(|_| error("integrity", ui_text!("errors.extractionVerificationFailed")))?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > size {
                return Err(error(
                    "integrity",
                    ui_text!("errors.extractedSizeDiffersFromDeclaration"),
                ));
            }
            output.write_all(&buffer[..n])?;
        }
        if count != size {
            return Err(error(
                "integrity",
                ui_text!("errors.incompleteExtractedData"),
            ));
        }
        output.sync_all()?;
    }
    Ok(())
}
