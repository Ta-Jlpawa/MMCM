//! 整合包模组传输。平台层负责认证、地址与跳转，本层只处理已授权响应的字节。
use super::files;
use crate::{
    adapters::modpack::{MAX_FILE, Result, error},
    domain::PackHashes,
};
use reqwest::{
    blocking::{RequestBuilder, Response},
    header,
};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const SEGMENT_THRESHOLD: u64 = 1024 * 1024;
const MIN_PART_SIZE: u64 = 512 * 1024;
const MAX_PART_SIZE: u64 = 4 * 1024 * 1024;
const MAX_FILE_CONNECTIONS: usize = 4;

/// 每个文件工作线程保留一个名额；只在剩余文件少于上限时借出额外连接。
pub(super) struct SegmentBudget {
    limit: usize,
    enabled: bool,
    counts: Mutex<(usize, usize)>, // 尚未结束的文件数、已借出的连接数
}
impl SegmentBudget {
    pub(super) fn new(limit: usize, files: usize, enabled: bool) -> Self {
        Self {
            limit,
            enabled,
            counts: Mutex::new((files, 0)),
        }
    }
    pub(super) fn file_finished(&self) {
        self.counts.lock().unwrap().0 -= 1;
    }
    fn part_size(&self, total: u64) -> Option<u64> {
        if !self.enabled || self.limit <= 1 || total < SEGMENT_THRESHOLD {
            return None;
        }
        let counts = self.counts.lock().unwrap();
        let spare = self.limit.saturating_sub(counts.0 + counts.1);
        let lanes = (1 + spare).min(MAX_FILE_CONNECTIONS) as u64;
        // 小文件有空闲连接才拆分；大文件保留后续可领取的区间，各段尽量等长。
        let parts = lanes
            .min(total / MIN_PART_SIZE)
            .max(total.div_ceil(MAX_PART_SIZE));
        (parts > 1).then(|| total.div_ceil(parts))
    }
    fn borrow(&self) -> Option<Extra<'_>> {
        let mut counts = self.counts.lock().unwrap();
        if counts.0.saturating_add(counts.1) >= self.limit {
            return None;
        }
        counts.1 += 1;
        Some(Extra(self))
    }
}
/// 一个文件的传输上下文。校验成功的写句柄可直接交接给同次导入的缓存复制。
pub struct ModTransfer<'a> {
    pool: &'a SegmentBudget,
    verified: Mutex<Option<File>>,
}
impl<'a> ModTransfer<'a> {
    pub(super) fn new(pool: &'a SegmentBudget) -> Self {
        Self {
            pool,
            verified: Mutex::new(None),
        }
    }
    pub(super) fn take_verified(&self) -> Option<File> {
        self.verified.lock().unwrap().take()
    }
    fn finish(&self, target: &Path, file: File, result: Result<()>) -> Result<()> {
        if result.is_ok() {
            *self.verified.lock().unwrap() = Some(file);
            return Ok(());
        }
        drop(file);
        cleanup(target, result)
    }
}
struct Extra<'a>(&'a SegmentBudget);
impl Drop for Extra<'_> {
    fn drop(&mut self) {
        self.0.counts.lock().unwrap().1 -= 1;
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ByteRange<'a> {
    start: u64,
    end: u64,
    validator: Option<&'a str>,
}
pub(crate) fn headers(mut request: RequestBuilder, range: Option<ByteRange<'_>>) -> RequestBuilder {
    if let Some(range) = range {
        request = request.header(header::ACCEPT_ENCODING, "identity").header(
            header::RANGE,
            format!("bytes={}-{}", range.start, range.end),
        );
        if let Some(value) = range.validator {
            request = request.header(header::IF_RANGE, value);
        }
    }
    request
}
struct Hashes {
    sha1: Option<Sha1>,
    sha256: Option<Sha256>,
    sha512: Option<Sha512>,
}
impl Hashes {
    fn new(expected: &PackHashes) -> Self {
        Self {
            sha1: expected.sha1.as_ref().map(|_| Sha1::new()),
            sha256: expected.sha256.as_ref().map(|_| Sha256::new()),
            sha512: expected.sha512.as_ref().map(|_| Sha512::new()),
        }
    }
    fn update(&mut self, data: &[u8]) {
        if let Some(h) = &mut self.sha1 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha256 {
            h.update(data);
        }
        if let Some(h) = &mut self.sha512 {
            h.update(data);
        }
    }
    fn verify(self, expected: &PackHashes) -> Result<()> {
        let actual = PackHashes {
            sha1: self.sha1.map(|h| format!("{:x}", h.finalize())),
            sha256: self.sha256.map(|h| format!("{:x}", h.finalize())),
            sha512: self.sha512.map(|h| format!("{:x}", h.finalize())),
        };
        if !files::matches(&actual, expected) {
            return Err(error("integrity", ui_text!("errors.modDigestMismatch")));
        }
        Ok(())
    }
}
fn create(path: &Path) -> Result<File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true).write(true).create_new(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1);
    }
    Ok(opts.open(path)?)
}
fn cleanup(path: &Path, result: Result<()>) -> Result<()> {
    if result.is_err() {
        fs::remove_file(path)?;
    }
    result
}
fn stream(
    input: &mut impl Read,
    output: &mut impl Write,
    expected: &PackHashes,
    size: Option<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    network: bool,
) -> Result<()> {
    let mut buf = vec![0; 256 * 1024];
    let mut hashes = Hashes::new(expected);
    let mut received = 0u64;
    let start = Instant::now();
    loop {
        files::cancelled(cancel)?;
        if network && start.elapsed() > Duration::from_secs(3600) {
            return Err(error(
                "downloadInterrupted",
                ui_text!("errors.fileDownloadTimedOut"),
            ));
        }
        let n = input.read(&mut buf).map_err(|e| {
            if network {
                error(
                    "downloadInterrupted",
                    format!(ui_text!("errors.downloadInterrupted"), e = e),
                )
            } else {
                e.into()
            }
        })?;
        if n == 0 {
            break;
        }
        received += n as u64;
        if received > size.unwrap_or(MAX_FILE) {
            return Err(error(
                "integrity",
                ui_text!("errors.modExceedsExpectedSize"),
            ));
        }
        output.write_all(&buf[..n])?;
        hashes.update(&buf[..n]);
        progress(received, size.unwrap_or(0));
    }
    if size.is_some_and(|n| n != received) {
        return Err(error("integrity", ui_text!("errors.modSizeMismatch")));
    }
    hashes.verify(expected)
}
pub(super) fn copy(
    source: &Path,
    target: &Path,
    hashes: &PackHashes,
    size: Option<u64>,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut input = files::open(source)?;
    let mut out = create(target)?;
    let result = stream(
        &mut input,
        &mut out,
        hashes,
        size,
        cancel,
        &mut |_, _| {},
        false,
    )
    .and_then(|()| Ok(out.sync_all()?));
    drop(out);
    cleanup(target, result)
}
pub(super) fn copy_verified(source: &mut File, target: &Path, cancel: &AtomicBool) -> Result<()> {
    source.rewind()?;
    let mut out = create(target)?;
    let mut buf = vec![0; 256 * 1024];
    let result = (|| {
        loop {
            files::cancelled(cancel)?;
            let n = source.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
        }
        Ok(out.sync_all()?)
    })();
    drop(out);
    cleanup(target, result)
}
type Request<'a> = dyn Fn(Option<ByteRange<'_>>) -> Result<Response> + Sync + 'a;

fn retry_response(
    request: &Request<'_>,
    range: Option<ByteRange<'_>>,
    cancel: &AtomicBool,
    stop: &AtomicBool,
) -> Result<Response> {
    for attempt in 0..3 {
        files::cancelled(cancel)?;
        if stop.load(Ordering::Relaxed) {
            return Err(error("partStopped", ui_text!("errors.segmentFinished")));
        }
        let mut delay = Duration::from_secs(1 << attempt);
        let failure = match request(range) {
            Ok(response) if matches!(response.status().as_u16(), 429 | 500..=599) => {
                let code = response.status().as_u16();
                if let Some(wait) = crate::adapters::remote_budget::retry_after(response.headers())
                {
                    delay = wait;
                }
                error(
                    if code == 429 {
                        "rateLimited"
                    } else {
                        "download"
                    },
                    format!(ui_text!("errors.downloadSourceReturnedHTTP"), code = code),
                )
            }
            Err(e) if matches!(e.code.as_str(), "network" | "download") => e,
            result => return result,
        };
        if delay > Duration::from_secs(60) {
            return Err(error(
                "retryLater",
                format!(
                    ui_text!("errors.sourceRequiresARetryAfterSeconds"),
                    seconds = delay.as_secs()
                ),
            ));
        }
        if attempt == 2 {
            return Err(failure);
        }
        let end = Instant::now() + delay;
        while Instant::now() < end {
            files::cancelled(cancel)?;
            if stop.load(Ordering::Relaxed) {
                return Err(error("partStopped", ui_text!("errors.segmentFinished")));
            }
            std::thread::sleep(
                end.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50)),
            );
        }
    }
    unreachable!()
}
pub(crate) fn download(
    target: &Path,
    hashes: &PackHashes,
    size: Option<u64>,
    transfer: &ModTransfer<'_>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    request: &Request<'_>,
) -> Result<()> {
    files::cancelled(cancel)?;
    if size.is_some_and(|n| n > MAX_FILE) {
        return Err(error(
            "packBudget",
            ui_text!("errors.modExceedsDownloadLimit"),
        ));
    }
    let mut complete = None;
    let pool = transfer.pool;
    if let Some(total) = size
        && (hashes.sha1.is_some() || hashes.sha256.is_some() || hashes.sha512.is_some())
        && let Some(part_size) = pool.part_size(total)
    {
        let range = ByteRange {
            start: 0,
            end: part_size - 1,
            validator: None,
        };
        let first = retry_response(request, Some(range), cancel, &AtomicBool::new(false))?;
        match first.status().as_u16() {
            200 => complete = Some(first),
            206 => {
                match segmented(
                    first,
                    target,
                    (total, part_size, hashes),
                    transfer,
                    cancel,
                    progress,
                    request,
                ) {
                    Err(e) if e.code == "rangeUnsupported" => progress(0, total),
                    other => return other,
                }
            }
            416 => (),
            _ => return Err(error("download", ui_text!("errors.segmentProbeFailed"))),
        }
    }
    files::cancelled(cancel)?;
    let mut response = match complete {
        Some(r) => r,
        None => retry_response(request, None, cancel, &AtomicBool::new(false))?,
    };
    if response.status().as_u16() != 200 {
        return Err(error(
            "download",
            ui_text!("errors.sourceDidNotReturnCompleteFile"),
        ));
    }
    let mut out = create(target)?;
    let result = stream(
        &mut response,
        &mut out,
        hashes,
        size,
        cancel,
        progress,
        true,
    )
    .and_then(|()| Ok(out.sync_all()?));
    transfer.finish(target, out, result)
}

fn validator(response: &Response) -> Option<&str> {
    let headers = response.headers();
    headers
        .get(header::ETAG)
        .and_then(|s| s.to_str().ok())
        .filter(|s| s.starts_with('"'))
        .or_else(|| headers.get(header::LAST_MODIFIED)?.to_str().ok())
}
fn part(
    mut response: Response,
    range: ByteRange<'_>,
    total: u64,
    file: &Mutex<File>,
    cancel: &AtomicBool,
    stop: &AtomicBool,
    mut report: impl FnMut(u64),
) -> Result<()> {
    let invalid = || {
        error(
            "rangeUnsupported",
            ui_text!("errors.inconsistentRangeResponse"),
        )
    };
    let len = range.end - range.start + 1;
    if response.status().as_u16() != 206
        || response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|s| s.to_str().ok())
            != Some(format!("bytes {}-{}/{total}", range.start, range.end).as_str())
        || response.content_length().is_some_and(|n| n != len)
        || response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|s| s != "identity")
        || range
            .validator
            .is_some_and(|old| validator(&response) != Some(old))
    {
        return Err(invalid());
    }
    let mut buf = vec![0; 128 * 1024];
    let mut done = 0;
    let mut last_report = Instant::now();
    loop {
        files::cancelled(cancel)?;
        if stop.load(Ordering::Relaxed) {
            return Err(error("partStopped", ui_text!("errors.segmentFinished")));
        }
        let n = response.read(&mut buf).map_err(|_| {
            error(
                "downloadInterrupted",
                ui_text!("errors.rangeResponseInterrupted"),
            )
        })?;
        if n == 0 {
            break;
        }
        done += n as u64;
        if done > len {
            return Err(invalid());
        }
        {
            let mut writer = file.lock().unwrap();
            writer.seek(SeekFrom::Start(range.start + done - n as u64))?;
            writer.write_all(&buf[..n])?;
        }
        if done == len || last_report.elapsed() >= Duration::from_millis(40) {
            report(done);
            last_report = Instant::now();
        }
    }
    if done != len {
        return Err(error(
            "downloadInterrupted",
            ui_text!("errors.incompleteRangeResponse"),
        ));
    }
    Ok(())
}

enum Event {
    Bytes(usize, u64),
    Finished(Result<()>),
}
fn segmented(
    first: Response,
    target: &Path,
    (total, part_size, hashes): (u64, u64, &PackHashes),
    transfer: &ModTransfer<'_>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    request: &Request<'_>,
) -> Result<()> {
    let tag = validator(&first).map(str::to_owned);
    let out = Mutex::new(create(target)?);
    let stop = AtomicBool::new(false);
    let next = AtomicU64::new(0);
    let count = total.div_ceil(part_size);
    let (tx, rx) = mpsc::sync_channel(32);
    let initial = Mutex::new(Some(first));
    let worker = || -> Result<()> {
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            files::cancelled(cancel)?;
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                return Ok(());
            }
            let range = ByteRange {
                start: index * part_size,
                end: total.min((index + 1) * part_size) - 1,
                validator: tag.as_deref(),
            };
            for attempt in 0..3 {
                files::cancelled(cancel)?;
                if stop.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let first = if index == 0 {
                    initial.lock().unwrap().take()
                } else {
                    None
                };
                let response = first
                    .map(Ok)
                    .unwrap_or_else(|| retry_response(request, Some(range), cancel, &stop));
                let result = response.and_then(|response| {
                    part(response, range, total, &out, cancel, &stop, |n| {
                        let _ = tx.send(Event::Bytes(index as usize, n));
                    })
                });
                match result {
                    Ok(()) => break,
                    Err(e) if attempt < 2 && e.code == "downloadInterrupted" => {
                        let _ = tx.send(Event::Bytes(index as usize, 0));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    };
    let result = (|| {
        let started = Instant::now();
        out.lock().unwrap().set_len(total)?;
        std::thread::scope(|scope| {
            let mut running = 0;
            let mut failure = None;
            let mut amounts = vec![0; count as usize];
            let mut done = 0;
            loop {
                if failure.is_none() && started.elapsed() > Duration::from_secs(3600) {
                    failure = Some(error(
                        "downloadInterrupted",
                        ui_text!("errors.fileDownloadTimedOut"),
                    ));
                    stop.store(true, Ordering::Relaxed);
                }
                while failure.is_none()
                    && running < MAX_FILE_CONNECTIONS
                    && next.load(Ordering::Relaxed) < count
                {
                    let permit = if running == 0 {
                        None
                    } else if let Some(p) = transfer.pool.borrow() {
                        Some(p)
                    } else {
                        break;
                    };
                    let tx = &tx;
                    let worker = &worker;
                    match std::thread::Builder::new().spawn_scoped(scope, move || {
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(worker))
                            .unwrap_or_else(|_| {
                                Err(error(
                                    "internal",
                                    ui_text!("errors.segmentWorkerStoppedUnexpectedly"),
                                ))
                            });
                        drop(permit);
                        let _ = tx.send(Event::Finished(result));
                    }) {
                        Ok(_) => running += 1,
                        Err(e) => {
                            failure = Some(e.into());
                            stop.store(true, Ordering::Relaxed);
                            break;
                        }
                    }
                }
                if running == 0 {
                    break;
                }
                match rx.recv_timeout(Duration::from_millis(40)) {
                    Ok(Event::Bytes(index, n)) => {
                        done = done - amounts[index] + n;
                        amounts[index] = n;
                        progress(done, total);
                    }
                    Ok(Event::Finished(result)) => {
                        running -= 1;
                        if let Err(e) = result
                            && failure.is_none()
                        {
                            failure = Some(e);
                            stop.store(true, Ordering::Relaxed);
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => (),
                    Err(_) => unreachable!("发送端在所有分段结束前有效"),
                }
            }
            failure.map_or(Ok(()), Err)
        })?;
        let mut writer = out.lock().unwrap();
        writer.sync_all()?;
        writer.rewind()?;
        stream(
            &mut *writer,
            &mut std::io::sink(),
            hashes,
            Some(total),
            cancel,
            &mut |_, _| {},
            false,
        )
    })();
    transfer.finish(target, out.into_inner().unwrap(), result)
}
