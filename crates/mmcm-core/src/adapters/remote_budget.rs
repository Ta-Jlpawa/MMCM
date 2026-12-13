//! 元数据请求共享配额；CDN 不进入 API 分钟窗口。
use crate::application::mod_provider::{RemoteError, RemoteResult, cancelled};
use reqwest::header::HeaderMap;
use std::{
    sync::{Mutex, atomic::AtomicBool},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub(super) struct Budget {
    state: Mutex<State>,
}
struct State {
    next: Instant,
    cooldown: Instant,
    reset: Option<Instant>,
    remaining: Option<u64>,
    active: usize,
}
pub(super) struct Permit<'a>(&'a Budget);
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active -= 1;
    }
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                next: Instant::now(),
                cooldown: Instant::now(),
                reset: None,
                remaining: None,
                active: 0,
            }),
        }
    }
}
impl Budget {
    pub fn acquire(&self, cancel: &AtomicBool) -> RemoteResult<Permit<'_>> {
        loop {
            cancelled(cancel)?;
            let wait = {
                let mut s = self.state.lock().map_err(|_| {
                    RemoteError::new("internal", ui_text!("errors.requestSchedulerUnavailable"))
                })?;
                let now = Instant::now();
                if s.reset.is_some_and(|end| end <= now) {
                    s.remaining = None;
                    s.reset = None;
                }
                let when = s.next.max(s.cooldown).max(if s.remaining == Some(0) {
                    s.reset.unwrap_or(now)
                } else {
                    now
                });
                let wait = when.saturating_duration_since(now);
                if wait > Duration::from_secs(60) {
                    return Err(RemoteError::new(
                        "rateLimited",
                        format!(
                            ui_text!("errors.platformQuotaUnavailableRetryInAboutSeconds"),
                            seconds = wait.as_secs()
                        ),
                    ));
                }
                if wait.is_zero() && s.active < 2 {
                    s.active += 1;
                    s.next = now + Duration::from_millis(260);
                    if let Some(n) = s.remaining.as_mut() {
                        *n = n.saturating_sub(1);
                    }
                    return Ok(Permit(self));
                }
                wait.max(Duration::from_millis(10))
                    .min(Duration::from_millis(50))
            };
            std::thread::sleep(wait);
        }
    }
    pub fn observe(&self, status: u16, headers: &HeaderMap) {
        let number = |key: &str| {
            headers
                .get(key)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
        };
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        if let Some(seconds) = number("x-ratelimit-reset") {
            s.reset = Some(now + Duration::from_secs(seconds.min(86400)));
            if let Some(remaining) = number("x-ratelimit-remaining") {
                let remaining = remaining.saturating_sub(s.active.saturating_sub(1) as u64);
                s.remaining = Some(s.remaining.map_or(remaining, |old| old.min(remaining)));
            }
        }
        if status == 429 {
            let delay = retry_after(headers)
                .or_else(|| number("x-ratelimit-reset").map(Duration::from_secs))
                .unwrap_or(Duration::from_secs(1));
            s.cooldown = s.cooldown.max(now + delay.min(Duration::from_secs(86400)));
        }
    }
}
pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let value = headers.get("retry-after")?.to_str().ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let time = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .timestamp();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    Some(Duration::from_secs(
        (time.max(0) as u64).saturating_sub(now),
    ))
}
