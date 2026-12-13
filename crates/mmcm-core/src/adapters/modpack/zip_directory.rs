//! 在 ZIP 库按名称建立索引之前核对中央目录，保留重复条目和 ZIP64 的真实计数。
use super::{MAX_ARCHIVE, MAX_ENTRIES, Result, error};
use std::io::{BufReader, Read, Seek, SeekFrom};

pub(super) fn count<R: Read + Seek>(reader: &mut BufReader<R>) -> Result<usize> {
    let length = reader.seek(SeekFrom::End(0))?;
    if length > MAX_ARCHIVE {
        return Err(error(
            "packBudget",
            ui_text!("errors.modpackArchiveTooLarge"),
        ));
    }
    let tail_length = length.min(65535 + 22);
    reader.seek(SeekFrom::End(-(tail_length as i64)))?;
    let mut tail = vec![0; tail_length as usize];
    reader.read_exact(&mut tail)?;
    let invalid = || {
        error(
            "invalidPack",
            ui_text!("errors.invalidZIPDirectoryOrSplitArchive"),
        )
    };
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&p| {
            tail[p..].starts_with(b"PK\x05\x06")
                && p + 22 + usize::from(u16::from_le_bytes([tail[p + 20], tail[p + 21]]))
                    == tail.len()
        })
        .ok_or_else(invalid)?;
    let header = &tail[end..];
    let u16_at = |p| u16::from_le_bytes([header[p], header[p + 1]]);
    let u32_at = |p| u32::from_le_bytes(header[p..p + 4].try_into().expect("固定长度"));
    if u16_at(4) != 0 || u16_at(6) != 0 {
        return Err(invalid());
    }
    let eocd = length - tail_length + end as u64;
    let mut entries = u64::from(u16_at(10));
    let mut bytes = u64::from(u32_at(12));
    let mut start = u64::from(u32_at(16));
    let mut boundary = eocd;
    if eocd >= 20 {
        reader.seek(SeekFrom::Start(eocd - 20))?;
        let mut loc = [0; 20];
        reader.read_exact(&mut loc)?;
        if loc.starts_with(b"PK\x06\x07") {
            boundary = u64::from_le_bytes(loc[8..16].try_into().expect("固定长度"));
            if loc[4..8] != [0; 4]
                || loc[16..20] != 1u32.to_le_bytes()
                || boundary.checked_add(56).is_none_or(|n| n > eocd - 20)
            {
                return Err(invalid());
            }
            reader.seek(SeekFrom::Start(boundary))?;
            let mut block = [0; 56];
            reader.read_exact(&mut block)?;
            if !block.starts_with(b"PK\x06\x06")
                || block[16..24] != [0; 8]
                || block[24..32] != block[32..40]
            {
                return Err(invalid());
            }
            entries = u64::from_le_bytes(block[32..40].try_into().expect("固定长度"));
            bytes = u64::from_le_bytes(block[40..48].try_into().expect("固定长度"));
            start = u64::from_le_bytes(block[48..56].try_into().expect("固定长度"));
        }
    }
    if entries > MAX_ENTRIES as u64 || bytes > 256 * 1024 * 1024 {
        return Err(error("packBudget", ui_text!("errors.zipDirectoryTooLarge")));
    }
    if start.checked_add(bytes) != Some(boundary) {
        return Err(invalid());
    }
    reader.seek(SeekFrom::Start(start))?;
    let mut position = start;
    for _ in 0..entries {
        let mut block = [0; 46];
        reader.read_exact(&mut block).map_err(|_| invalid())?;
        if !block.starts_with(b"PK\x01\x02") {
            return Err(invalid());
        }
        let n = u16::from_le_bytes([block[28], block[29]]);
        if n == 0 || n > 2048 {
            return Err(error("packPath", ui_text!("errors.archiveNameTooLong")));
        }
        let extra = u16::from_le_bytes([block[30], block[31]]);
        let comment = u16::from_le_bytes([block[32], block[33]]);
        let skip = i64::from(n) + i64::from(extra) + i64::from(comment);
        position += 46 + skip as u64;
        if position > boundary {
            return Err(invalid());
        }
        reader.seek_relative(skip)?;
    }
    if position != boundary {
        return Err(invalid());
    }
    reader.rewind()?;
    Ok(entries as usize)
}
