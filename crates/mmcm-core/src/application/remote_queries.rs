//! 同键元数据请求共享结果；取消属于等待方，最后一个等待方离开才取消传输。
use super::mod_provider::*;
use crate::domain::*;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

#[derive(Clone)]
enum Value {
    Versions(Vec<RemoteVersion>),
    Project(OnlineProject),
    Projects(Vec<OnlineProject>),
}
struct Group {
    waiting: AtomicUsize,
    cancel: AtomicBool,
}
struct Flight {
    result: Mutex<Option<RemoteResult<Value>>>,
    waiting: AtomicUsize,
    group: Arc<Group>,
}
#[derive(Clone)]
pub struct SharedQueries {
    provider: Arc<dyn ModProvider>,
    flights: Arc<Mutex<BTreeMap<String, Arc<Flight>>>>,
    active: Arc<AtomicUsize>,
}
struct Lease {
    owner: SharedQueries,
    key: String,
    flight: Arc<Flight>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut flights = self.owner.flights.lock().unwrap_or_else(|p| p.into_inner());
        if self.flight.waiting.fetch_sub(1, Ordering::SeqCst) == 1
            && flights
                .get(&self.key)
                .is_some_and(|f| Arc::ptr_eq(f, &self.flight))
        {
            flights.remove(&self.key);
        }
        if self.flight.group.waiting.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.flight.group.cancel.store(true, Ordering::SeqCst);
        }
    }
}
impl SharedQueries {
    pub fn new(provider: Arc<dyn ModProvider>) -> Self {
        Self {
            provider,
            flights: Arc::default(),
            active: Arc::default(),
        }
    }
    fn reserve(&self, keys: &[String]) -> (Vec<Lease>, Vec<(String, Arc<Flight>)>) {
        let group = Arc::new(Group {
            waiting: AtomicUsize::new(0),
            cancel: AtomicBool::new(false),
        });
        let mut flights = self.flights.lock().unwrap_or_else(|p| p.into_inner());
        let mut owned = vec![];
        let leases = keys
            .iter()
            .map(|key| {
                if flights.contains_key(key) {
                    crate::storage::diagnostics::count(
                        &crate::storage::diagnostics::SHARED_WAITERS,
                        1,
                    );
                }
                let flight = flights
                    .entry(key.clone())
                    .or_insert_with(|| {
                        let f = Arc::new(Flight {
                            result: Mutex::new(None),
                            waiting: AtomicUsize::new(0),
                            group: group.clone(),
                        });
                        owned.push((key.clone(), f.clone()));
                        f
                    })
                    .clone();
                flight.waiting.fetch_add(1, Ordering::SeqCst);
                flight.group.waiting.fetch_add(1, Ordering::SeqCst);
                Lease {
                    owner: self.clone(),
                    key: key.clone(),
                    flight,
                }
            })
            .collect();
        (leases, owned)
    }
    fn launch(
        &self,
        owned: Vec<(String, Arc<Flight>)>,
        work: impl FnOnce(&dyn ModProvider, &AtomicBool) -> Vec<RemoteResult<Value>> + Send + 'static,
    ) {
        if owned.is_empty() {
            return;
        }
        let owner = self.clone();
        std::thread::spawn(move || {
            let cancel = &owned[0].1.group.cancel;
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                loop {
                    if cancel.load(Ordering::SeqCst) {
                        return vec![
                            Err(RemoteError::new(
                                "cancelled",
                                ui_text!("errors.queryCancelled")
                            ));
                            owned.len()
                        ];
                    }
                    if owner
                        .active
                        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                            (n < 2).then_some(n + 1)
                        })
                        .is_ok()
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                struct Permit(Arc<AtomicUsize>);
                impl Drop for Permit {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::SeqCst);
                    }
                }
                let _permit = Permit(owner.active.clone());
                work(owner.provider.as_ref(), cancel)
            }))
            .unwrap_or_else(|_| {
                vec![
                    Err(RemoteError::new(
                        "internal",
                        ui_text!("errors.platformQueryInterrupted")
                    ));
                    owned.len()
                ]
            });
            let mut flights = owner.flights.lock().unwrap_or_else(|p| p.into_inner());
            for ((key, flight), value) in owned.into_iter().zip(result) {
                *flight.result.lock().unwrap_or_else(|p| p.into_inner()) = Some(value);
                if flights.get(&key).is_some_and(|f| Arc::ptr_eq(f, &flight)) {
                    flights.remove(&key);
                }
            }
        });
    }
    fn wait(lease: &Lease, cancel: &AtomicBool) -> RemoteResult<Value> {
        loop {
            cancelled(cancel)?;
            if let Some(result) = lease
                .flight
                .result
                .lock()
                .map_err(|_| {
                    RemoteError::new("internal", ui_text!("errors.queryResultsUnavailable"))
                })?
                .clone()
            {
                return result;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn query(
        &self,
        key: String,
        cancel: &AtomicBool,
        work: impl FnOnce(&dyn ModProvider, &AtomicBool) -> RemoteResult<Value> + Send + 'static,
    ) -> RemoteResult<Value> {
        cancelled(cancel)?;
        let (leases, owned) = self.reserve(&[key]);
        self.launch(owned, move |p, c| vec![work(p, c)]);
        Self::wait(&leases[0], cancel)
    }
}
impl ModProvider for SharedQueries {
    fn ensure_available(&self) -> RemoteResult<()> {
        self.provider.ensure_available()
    }
    fn identify(&self, hash: &str, c: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>> {
        let hash = hash.to_owned();
        match self.query(format!("hash:{hash}"), c, move |p, c| {
            p.identify(&hash, c).map(Value::Versions)
        })? {
            Value::Versions(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    fn identify_pack(&self, ids: &[String], c: &AtomicBool) -> RemoteResult<Vec<RemoteVersion>> {
        let ids = ids.to_owned();
        let key = format!("pack-hashes:{}", serde_json::json!(ids));
        match self.query(key, c, move |p, c| {
            p.identify_pack(&ids, c).map(Value::Versions)
        })? {
            Value::Versions(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    fn versions(
        &self,
        project: &str,
        mc: &str,
        loader: &str,
        c: &AtomicBool,
    ) -> RemoteResult<Vec<RemoteVersion>> {
        let (p, m, l) = (project.to_owned(), mc.to_owned(), loader.to_owned());
        let key = format!("versions:{}", serde_json::json!([p, m, l]));
        match self.query(key, c, move |provider, c| {
            provider.versions(&p, &m, &l, c).map(Value::Versions)
        })? {
            Value::Versions(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    fn version(&self, id: &str, c: &AtomicBool) -> RemoteResult<RemoteVersion> {
        let id = id.to_owned();
        match self.query(format!("version:{id}"), c, move |p, c| {
            p.version(&id, c).map(|v| Value::Versions(vec![v]))
        })? {
            Value::Versions(mut v) => Ok(v.remove(0)),
            _ => unreachable!(),
        }
    }
    fn search(&self, q: &str, c: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let q = q.to_owned();
        match self.query(format!("search:{q}"), c, move |p, c| {
            p.search(&q, c).map(Value::Projects)
        })? {
            Value::Projects(v) => Ok(v),
            _ => unreachable!(),
        }
    }
    fn project(&self, id: &str, c: &AtomicBool) -> RemoteResult<OnlineProject> {
        let id = id.to_owned();
        match self.query(format!("project:{id}"), c, move |p, c| {
            p.project(&id, c).map(Value::Project)
        })? {
            Value::Project(p) => Ok(p),
            _ => unreachable!(),
        }
    }
    fn projects(&self, ids: &[String], cancel: &AtomicBool) -> RemoteResult<Vec<OnlineProject>> {
        let mut ids = ids.to_vec();
        ids.sort();
        ids.dedup();
        let mut result = vec![];
        for batch in ids.chunks(50) {
            cancelled(cancel)?;
            let keys: Vec<_> = batch.iter().map(|id| format!("project:{id}")).collect();
            let (leases, owned) = self.reserve(&keys);
            let query: Vec<_> = owned.iter().map(|(key, _)| key[8..].to_owned()).collect();
            self.launch(owned, move |p, c| match p.projects(&query, c) {
                Ok(values) => query
                    .iter()
                    .map(|id| {
                        values
                            .iter()
                            .find(|p| p.id == *id)
                            .cloned()
                            .map(Value::Project)
                            .ok_or_else(|| {
                                RemoteError::new(
                                    "notFound",
                                    format!(
                                        ui_text!("errors.platformDidNotReturnProject"),
                                        id = id
                                    ),
                                )
                            })
                    })
                    .collect(),
                Err(e) => vec![Err(e); query.len()],
            });
            for lease in &leases {
                match Self::wait(lease, cancel)? {
                    Value::Project(p) => result.push(p),
                    _ => unreachable!(),
                }
            }
        }
        Ok(result)
    }
    fn pack_file(&self, reference: &FileRef, cancel: &AtomicBool) -> RemoteResult<FixedPackFile> {
        self.provider.pack_file(reference, cancel)
    }
    fn download_pack_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.download_pack_file_with_budget(reference, file, target, cancel, progress, None)
    }
    fn download_pack_file_with_budget(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
        budget: Option<&crate::application::modpacks::transfer::ModTransfer<'_>>,
    ) -> RemoteResult<()> {
        self.provider
            .download_pack_file_with_budget(reference, file, target, cancel, progress, budget)
    }
    fn download_file(
        &self,
        reference: &FileRef,
        file: &RemoteFile,
        target: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.provider
            .download_file(reference, file, target, cancel, progress)
    }
    fn download(
        &self,
        f: &RemoteFile,
        p: &Path,
        c: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> RemoteResult<()> {
        self.provider.download(f, p, c, progress)
    }
}
