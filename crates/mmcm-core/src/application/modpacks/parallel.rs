//! 有界工作线程按需领取文件，结束后按原顺序交回结果。
use super::files;
use crate::adapters::modpack::{Result, error};
use std::{
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    thread,
};

pub(super) fn map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    cancel: &AtomicBool,
    run: impl Fn(&T) -> Result<R> + Sync,
) -> Result<Vec<R>> {
    if workers <= 1 || items.len() <= 1 {
        return items
            .iter()
            .map(|item| {
                files::cancelled(cancel)?;
                run(item)
            })
            .collect();
    }
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let worker = || {
        let mut results = Vec::new();
        while !stop.load(Relaxed) && !cancel.load(Relaxed) {
            let index = next.fetch_add(1, Relaxed);
            let Some(item) = items.get(index) else { break };
            let result = run(item);
            if result.is_err() {
                stop.store(true, Relaxed);
            }
            results.push((index, result));
        }
        results
    };
    thread::scope(|scope| {
        let mut threads = Vec::new();
        for _ in 1..workers.min(items.len()) {
            threads.push(thread::Builder::new().spawn_scoped(scope, worker)?);
        }
        let mut results = worker();
        for thread in threads {
            results.extend(thread.join().map_err(|_| {
                error(
                    "internal",
                    ui_text!("errors.modpackDownloadWorkerStoppedUnexpectedly"),
                )
            })?);
        }
        files::cancelled(cancel)?;
        results.sort_unstable_by_key(|(index, _)| *index);
        results.into_iter().map(|(_, result)| result).collect()
    })
}
