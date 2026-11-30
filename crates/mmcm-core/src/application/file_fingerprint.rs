//! CurseForge 指纹只用于索引候选；完整 SHA-1 和大小用于确认原始文件身份。
use super::mod_provider::{RemoteError, RemoteResult, cancelled};
use serde::{Deserialize, Serialize};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Seek},
    path::Path,
    sync::atomic::AtomicBool,
};
#[derive(Clone, Serialize, Deserialize)]
pub struct Fingerprint {
    pub murmur2: u32,
    pub sha1: String,
    pub size: u64,
}
pub fn read(path: &Path, expected: &str, cancel: &AtomicBool) -> RemoteResult<Fingerprint> {
    let mut input =
        super::scan::open_read(path).map_err(|_| RemoteError::new("io", "无法稳定读取模组文件"))?;
    let size = input
        .metadata()
        .map_err(|_| RemoteError::new("io", "无法读取模组大小"))?
        .len();
    if size > super::binary_files::MAX_JAR_BYTES {
        return Err(RemoteError::new("restricted", "模组文件超出读取预算"));
    }
    let mut a = Sha256::new();
    let mut b = Sha1::new();
    let mut normalized = 0u32;
    let mut buffer = [0; 65536];
    loop {
        cancelled(cancel)?;
        let n = input
            .read(&mut buffer)
            .map_err(|_| RemoteError::new("io", "读取模组中断"))?;
        if n == 0 {
            break;
        }
        a.update(&buffer[..n]);
        b.update(&buffer[..n]);
        normalized += buffer[..n].iter().filter(|v| !space(**v)).count() as u32;
    }
    if format!("{:x}", a.finalize()) != expected {
        return Err(RemoteError::new(
            "stalePlan",
            "模组内容已变化，请刷新后重试",
        ));
    }
    input
        .rewind()
        .map_err(|_| RemoteError::new("io", "无法重新定位模组文件"))?;
    let mut h = 1 ^ normalized;
    let mut tail = [0u8; 4];
    let mut used = 0;
    loop {
        cancelled(cancel)?;
        let n = input
            .read(&mut buffer)
            .map_err(|_| RemoteError::new("io", "读取指纹中断"))?;
        if n == 0 {
            break;
        }
        for v in &buffer[..n] {
            if space(*v) {
                continue;
            }
            tail[used] = *v;
            used += 1;
            if used == 4 {
                let mut k = u32::from_le_bytes(tail);
                k = k.wrapping_mul(0x5bd1e995);
                k ^= k >> 24;
                k = k.wrapping_mul(0x5bd1e995);
                h = h.wrapping_mul(0x5bd1e995) ^ k;
                tail = [0; 4];
                used = 0;
            }
        }
    }
    if used > 0 {
        h ^= u32::from_le_bytes(tail);
        h = h.wrapping_mul(0x5bd1e995);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(0x5bd1e995);
    h ^= h >> 15;
    Ok(Fingerprint {
        murmur2: if normalized == 0 { 0 } else { h },
        sha1: format!("{:x}", b.finalize()),
        size,
    })
}
fn space(v: u8) -> bool {
    matches!(v, 9 | 10 | 13 | 32)
}
