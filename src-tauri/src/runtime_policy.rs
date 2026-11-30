use std::{error::Error, fmt};

pub const MINIMUM_VERSION: &str = env!("MMCM_MIN_WEBVIEW2");
pub const DOWNLOAD_URL: &str = env!("MMCM_WEBVIEW2_URL");

#[derive(Debug)]
pub struct RuntimeRequirementError(pub String);

impl fmt::Display for RuntimeRequirementError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}
impl Error for RuntimeRequirementError {}

// 使用四段数字比较，不能按字符串排序运行时版本。
fn version_parts(version: &str) -> Option<[u32; 4]> {
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 4
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Some([
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
        parts[3].parse().ok()?,
    ])
}

pub fn validate_version(version: &str) -> Result<(), RuntimeRequirementError> {
    let minimum = version_parts(MINIMUM_VERSION)
        .ok_or_else(|| RuntimeRequirementError("程序运行时条件无效，请重新获取标准包。".into()))?;
    let actual = version_parts(version).ok_or_else(|| {
        RuntimeRequirementError(format!("无法确认系统 WebView2 版本：{version}。"))
    })?;
    if actual < minimum {
        return Err(RuntimeRequirementError(format!(
            "系统 WebView2 版本为 {version}，本标准包要求至少 {MINIMUM_VERSION}。请更新系统运行时后重试。"
        )));
    }
    Ok(())
}
