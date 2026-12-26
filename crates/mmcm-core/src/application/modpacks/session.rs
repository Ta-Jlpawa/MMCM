//! 单个执行会话、有限的只读计划与绑定修订的用户决定。
use super::{
    archive::{ImportArchive, OutputSnapshot},
    export::ExportTree,
    files,
    progress::Downloads,
};
use crate::{
    adapters::modpack::{Result, error},
    application::library::{LibraryService, online::OnlineService},
    domain::*,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const IDLE: Duration = Duration::from_secs(30 * 60);
#[derive(Clone)]
pub(super) enum Plan {
    Import {
        archive: ImportArchive,
        pack: PackDefinition,
    },
    Export(Arc<ExportPreview>),
}

// 目录扫描只涉及本次导出，释放计划不等待慢盘上的文件操作。
pub(super) struct ExportPreview {
    tree: Mutex<ExportTree>,
    stopped: AtomicBool,
}
impl Plan {
    fn stop_preview(&self) {
        if let Self::Export(preview) = self {
            preview.stopped.store(true, Ordering::Release);
        }
    }
}
struct Record {
    plan: Plan,
    last: Instant,
    job: Arc<Job>,
}
#[derive(Clone)]
struct Selection {
    kind: PackPicker,
    path: PathBuf,
    output: Option<OutputSnapshot>,
    last: Instant,
}
#[derive(Default)]
struct State {
    closing: bool,
    plans: BTreeMap<String, Record>,
    selections: BTreeMap<String, Selection>,
    active: Option<String>,
}
#[derive(Clone)]
pub struct PackService {
    pub(super) http: super::http::PackHttp,
    pub(super) library: LibraryService,
    pub(super) online: OnlineService,
    state: Arc<Mutex<State>>,
}
pub(super) struct Job {
    inner: Mutex<(PackProgress, Option<PackDecision>)>,
    downloads: Mutex<Downloads>,
    wake: Condvar,
    pub cancel: AtomicBool,
}

impl Job {
    fn new(id: &str) -> Self {
        Self {
            inner: Mutex::new((
                PackProgress {
                    ui: None,
                    id: id.into(),
                    revision: 0,
                    state: PackState::Ready,
                    phase: ui_text!("progress.ready").into(),
                    done_bytes: 0,
                    current_file: None,
                    download: None,
                    total_bytes: None,
                    completed_files: 0,
                    total_files: 0,
                    question: None,
                    error: None,
                    outcome: None,
                },
                None,
            )),
            downloads: Mutex::default(),
            wake: Condvar::new(),
            cancel: AtomicBool::new(false),
        }
    }
    pub fn phase(&self, state: PackState, phase: &str) {
        let mut job = self.inner.lock().unwrap();
        job.0.state = state;
        job.0.phase = phase.into();
        job.0.current_file = None;
        job.0.done_bytes = 0;
        job.0.total_bytes = None;
        job.0.question = None;
        job.0.completed_files = 0;
        job.0.total_files = 0;
        self.downloads.lock().unwrap().visible = false;
    }
    pub fn phase_name(&self) -> String {
        self.inner.lock().unwrap().0.phase.clone()
    }
    pub fn progress(&self, phase: &str, bytes: u64, total: u64) {
        let mut job = self.inner.lock().unwrap();
        job.0.phase = phase.into();
        job.0.done_bytes = if total > 0 { bytes.min(total) } else { 0 };
        job.0.total_bytes = (total > 0).then_some(total);
    }
    pub fn file_progress(&self, path: &str, bytes: u64, total: u64) {
        let mut job = self.inner.lock().unwrap();
        self.downloads.lock().unwrap().visible = false;
        if job.0.current_file.as_deref() != Some(path) {
            job.0.current_file = Some(path.into());
        }
        job.0.done_bytes = if total > 0 { bytes.min(total) } else { 0 };
        job.0.total_bytes = (total > 0).then_some(total);
    }
    pub(super) fn export_files(
        &self,
        phase: &str,
        completed: usize,
        total: usize,
        path: Option<&str>,
    ) {
        let mut job = self.inner.lock().unwrap();
        if self.cancel.load(Ordering::Relaxed) {
            return;
        }
        let view = &mut job.0;
        if view.phase != phase {
            view.phase = phase.into();
        }
        view.completed_files = completed as u32;
        view.total_files = total as u32;
        view.current_file = path.map(str::to_owned);
        view.done_bytes = 0;
        view.total_bytes = None;
    }
    pub fn files(&self, completed: usize, total: usize) {
        let mut job = self.inner.lock().unwrap();
        job.0.completed_files = completed as u32;
        job.0.total_files = total as u32;
    }
    pub fn file_completed(&self) {
        self.inner.lock().unwrap().0.completed_files += 1;
    }
    pub fn plan_downloads<'a>(&self, files: impl IntoIterator<Item = (&'a str, Option<u64>)>) {
        let files: Vec<_> = files.into_iter().collect();
        let mut downloads = self.downloads.lock().unwrap();
        for (path, size) in files {
            downloads.plan(path, size);
        }
    }
    pub fn download<T>(
        &self,
        path: &str,
        size: Option<u64>,
        run: impl FnOnce(&mut dyn FnMut(u64, u64)) -> Result<T>,
    ) -> Result<T> {
        self.downloads.lock().unwrap().start(path, size);
        let mut observed = 0;
        let result = run(&mut |done, total| {
            observed = done;
            self.downloads
                .lock()
                .unwrap()
                .update(path, done, (total > 0).then_some(total));
        });
        self.downloads
            .lock()
            .unwrap()
            .finish(path, result.as_ref().ok().map(|_| size.unwrap_or(observed)));
        result
    }
    pub fn download_reused(&self, path: &str) {
        self.downloads.lock().unwrap().reuse(path);
    }
    pub fn omit_download(&self, path: &str) {
        self.downloads.lock().unwrap().omit(path);
    }
    fn snapshot(&self) -> PackProgress {
        let mut view = self.inner.lock().unwrap().0.clone();
        if matches!(view.state, PackState::Installing | PackState::Acquiring) {
            view.download = self.downloads.lock().unwrap().snapshot();
        }
        view.ui = crate::domain::UiMessage::describe(&view.phase);
        view
    }
    pub fn ask(&self, question: PackQuestion) -> Result<PackDecision> {
        let mut job = self.inner.lock().unwrap();
        files::cancelled(&self.cancel)?;
        if job.0.state == PackState::Packing {
            job.0.completed_files = 0;
            job.0.total_files = 0;
        }
        job.0.state = PackState::AwaitingDecision;
        job.0.revision = job.0.revision.saturating_add(1);
        job.0.question = Some(question);
        job.0.phase = ui_text!("progress.waitingForInput").into();
        job.0.current_file = None;
        job.0.total_bytes = None;
        self.downloads.lock().unwrap().visible = false;
        job.1 = None;
        loop {
            files::cancelled(&self.cancel)?;
            if let Some(answer) = job.1.take() {
                job.0.question = None;
                job.0.state = PackState::Acquiring;
                return Ok(answer);
            }
            job = self.wake.wait(job).unwrap();
        }
    }
    fn respond(&self, revision: u32, decision: PackDecision) -> Result<()> {
        let mut job = self.inner.lock().unwrap();
        if job.0.revision != revision
            || job.0.state != PackState::AwaitingDecision
            || job.1.is_some()
        {
            return Err(error(
                "staleDecision",
                ui_text!("errors.confirmationExpiredCheckLatestStatus"),
            ));
        }
        let valid = match (&job.0.question, &decision) {
            (Some(PackQuestion::Export { .. }), PackDecision::Export) => true,
            (
                Some(PackQuestion::Java { .. }),
                PackDecision::DownloadJava | PackDecision::UseJava { .. } | PackDecision::SkipJava,
            ) => true,
            (
                Some(PackQuestion::Environment { .. }),
                PackDecision::Retry | PackDecision::SkipEnvironment,
            ) => true,
            (
                Some(PackQuestion::Environment {
                    repairable: true, ..
                }),
                PackDecision::RepairEnvironment,
            ) => true,
            (Some(PackQuestion::Files { .. }), PackDecision::Retry) => true,
            (
                Some(PackQuestion::Files {
                    missing,
                    replaceable_ids,
                    ..
                }),
                PackDecision::Files {
                    skip_ids,
                    replacements,
                },
            ) => {
                (!skip_ids.is_empty() || !replacements.is_empty())
                    && skip_ids.iter().all(|id| {
                        missing.iter().any(|m| m.id == *id) && !replacements.contains_key(id)
                    })
                    && replacements.keys().all(|id| replaceable_ids.contains(id))
            }
            _ => false,
        };
        if !valid {
            return Err(error(
                "invalidDecision",
                ui_text!("errors.choiceDoesNotMatchPendingRequest"),
            ));
        }
        job.0.revision = job.0.revision.saturating_add(1);
        job.1 = Some(decision);
        job.0.question = None;
        job.0.state = PackState::Acquiring;
        job.0.phase = ui_text!("progress.applyingSelection").into();
        self.wake.notify_all();
        Ok(())
    }
    fn stop(&self) {
        let mut job = self.inner.lock().unwrap();
        if matches!(
            job.0.state,
            PackState::Completed | PackState::Cancelled | PackState::Failed
        ) {
            return;
        }
        self.cancel.store(true, Ordering::Release);
        if job.0.state != PackState::Committing {
            job.0.state = PackState::Cancelling;
            job.0.phase = ui_text!("progress.cancellingAndCleaningUp").into();
        }
        self.wake.notify_all();
    }
}

impl PackService {
    pub fn new(library: LibraryService, online: OnlineService) -> Self {
        Self {
            http: super::http::PackHttp::new(),
            library,
            online,
            state: Arc::default(),
        }
    }
    #[cfg(feature = "transaction-test-hooks")]
    pub fn with_fixture_origin(
        library: LibraryService,
        online: OnlineService,
        origin: String,
    ) -> Result<Self> {
        let mut service = Self::new(library, online);
        service.http = super::http::PackHttp::test_origin(origin)?;
        Ok(service)
    }
    /// 仅原生文件选择器调用；网页命令接收句柄，不能登记任意路径。
    pub fn selection(&self, kind: PackPicker, path: PathBuf) -> Result<PackSelection> {
        let output = if kind == PackPicker::Output {
            Some(OutputSnapshot::capture(&path, &AtomicBool::new(false))?)
        } else {
            files::open(&path)?;
            None
        };
        let mut state = self.state.lock().unwrap();
        state.selections.retain(|_, s| s.last.elapsed() < IDLE);
        if state.selections.len() >= 256 {
            return Err(error(
                "busy",
                ui_text!("errors.selectionLimitReachedReopenTheOperation"),
            ));
        }
        let handle = uuid::Uuid::new_v4().to_string();
        let exists = output.as_ref().is_some_and(|o| o.previous.is_some());
        state.selections.insert(
            handle.clone(),
            Selection {
                kind,
                path: path.clone(),
                output,
                last: Instant::now(),
            },
        );
        Ok(PackSelection {
            handle,
            path: path.display().to_string(),
            exists,
        })
    }
    fn selected(&self, id: &str, kind: PackPicker) -> Result<Selection> {
        self.state
            .lock()
            .unwrap()
            .selections
            .get(id)
            .filter(|s| s.kind == kind && s.last.elapsed() < IDLE)
            .cloned()
            .ok_or_else(|| {
                error(
                    "staleSelection",
                    ui_text!("errors.selectionExpiredSelectAgain"),
                )
            })
    }
    pub(super) fn selected_path(&self, id: &str, kind: PackPicker) -> Result<PathBuf> {
        Ok(self.selected(id, kind)?.path)
    }
    pub fn inspect(&self, request: PackInspectRequest) -> Result<PackInspection> {
        let id = uuid::Uuid::new_v4().to_string();
        let (plan, info) = match &request {
            PackInspectRequest::Import { selection } => {
                let archive = self.selected_path(selection, PackPicker::Import)?;
                let (archive, pack) = ImportArchive::inspect(archive)?;
                let info = PackInspection {
                    id: id.clone(),
                    revision: 0,
                    importing: true,
                    format: pack.format,
                    metadata: pack.metadata.clone(),
                    environment: pack.environment.clone(),
                    source_directory: Some(archive.path.display().to_string()),
                    shared_directory: false,
                    selected: pack.files.iter().filter(|f| f.required).count() as u32,
                    bytes: pack
                        .files
                        .iter()
                        .filter(|f| f.required)
                        .filter_map(|f| f.size)
                        .sum(),
                    warnings: pack.warnings.clone(),
                    blockers: vec![],
                };
                (Plan::Import { archive, pack }, info)
            }
            _ => {
                let tree = ExportTree::inspect(&self.library, &request)?;
                let (count, bytes) = tree.count();
                let info = PackInspection {
                    id: id.clone(),
                    revision: 0,
                    importing: false,
                    format: PackFormat::Modrinth,
                    metadata: PackMetadata {
                        name: tree.name.clone(),
                        version: "1.0".into(),
                        author: String::new(),
                        summary: String::new(),
                    },
                    environment: tree.environment.clone(),
                    source_directory: tree.data_root.as_ref().map(|p| p.display().to_string()),
                    shared_directory: tree.shared,
                    selected: count,
                    bytes,
                    warnings: vec![],
                    blockers: vec![],
                };
                (
                    Plan::Export(Arc::new(ExportPreview {
                        tree: Mutex::new(tree),
                        stopped: AtomicBool::new(false),
                    })),
                    info,
                )
            }
        };
        let mut state = self.state.lock().unwrap();
        let active = state.active.clone();
        state
            .plans
            .retain(|id, r| Some(id) == active.as_ref() || r.last.elapsed() < IDLE);
        if state.plans.len() - usize::from(state.active.is_some()) >= 4 {
            return Err(error(
                "busy",
                ui_text!("errors.fourPlansPendingCloseOneFirst"),
            ));
        }
        state.plans.insert(
            id.clone(),
            Record {
                plan,
                last: Instant::now(),
                job: Arc::new(Job::new(&id)),
            },
        );
        Ok(info)
    }
    pub fn estimate(&self, id: &str, selected: &[String]) -> Result<PackEstimate> {
        let mut state = self.state.lock().unwrap();
        let record = record(&mut state, id)?;
        match &record.plan {
            Plan::Export(preview) => {
                let preview = Arc::clone(preview);
                drop(state);
                ExportTree::estimate(&preview.tree, selected, &preview.stopped)
            }
            Plan::Import { pack, .. } => {
                let mut result = PackEstimate::default();
                for f in pack
                    .files
                    .iter()
                    .filter(|f| f.required || selected.contains(&f.id))
                {
                    result.files += 1;
                    result.bytes += f.size.unwrap_or(0);
                }
                Ok(result)
            }
        }
    }
    pub fn defaults(&self, id: &str) -> Result<Vec<String>> {
        let mut s = self.state.lock().unwrap();
        let r = record(&mut s, id)?;
        Ok(match &r.plan {
            Plan::Import { .. } => vec![],
            Plan::Export(preview) => {
                let preview = Arc::clone(preview);
                drop(s);
                preview.tree.lock().unwrap().defaults()
            }
        })
    }
    pub fn page(
        &self,
        id: &str,
        parent: &str,
        offset: usize,
        limit: usize,
    ) -> Result<PackEntryPage> {
        let mut s = self.state.lock().unwrap();
        let r = record(&mut s, id)?;
        match &r.plan {
            Plan::Export(preview) => {
                let preview = Arc::clone(preview);
                drop(s);
                preview
                    .tree
                    .lock()
                    .unwrap()
                    .page(parent, offset, limit, &preview.stopped)
            }
            Plan::Import { pack, .. } => {
                if !parent.is_empty() {
                    return Err(error(
                        "invalidEntry",
                        ui_text!("errors.folderNotInImportManifest"),
                    ));
                }
                Ok(PackEntryPage {
                    total: pack.files.len() as u32,
                    entries: pack
                        .files
                        .iter()
                        .skip(offset)
                        .take(limit.clamp(1, 200))
                        .map(|f| PackEntry {
                            id: f.id.clone(),
                            path: if f.path.is_empty() {
                                f.id.clone()
                            } else {
                                f.path.clone()
                            },
                            category: if f.is_mod {
                                ui_text!("backend.mods")
                            } else {
                                ui_text!("backend.files")
                            }
                            .into(),
                            directory: false,
                            selected: f.required,
                            bytes: f.size.unwrap_or(0),
                            required: f.required,
                            enabled: true,
                        })
                        .collect(),
                })
            }
        }
    }
    pub fn execute(&self, id: &str, options: PackExecuteOptions) -> Result<PackProgress> {
        let (plan, job) = {
            let mut s = self.state.lock().unwrap();
            if s.closing {
                return Err(error(
                    "closing",
                    ui_text!("errors.finishingModpackOperation"),
                ));
            }
            if s.active.is_some() {
                return Err(error(
                    "busy",
                    ui_text!("errors.anotherModpackOperationIsRunning"),
                ));
            }
            let r = record(&mut s, id)?;
            let mut view = r.job.inner.lock().unwrap();
            if view.0.state != PackState::Ready {
                return Err(error("stalePlan", ui_text!("errors.planAlreadyExecuted")));
            }
            if !matches!(
                (&r.plan, &options),
                (Plan::Import { .. }, PackExecuteOptions::Import { .. })
                    | (Plan::Export(_), PackExecuteOptions::Export { .. })
            ) {
                return Err(error(
                    "invalidState",
                    ui_text!("errors.operationAndPlanTypesDiffer"),
                ));
            }
            r.plan.stop_preview();
            view.0.state = PackState::Inspecting;
            view.0.phase = ui_text!("progress.recheckingPlan").into();
            drop(view);
            let result = (r.plan.clone(), r.job.clone());
            s.active = Some(id.into());
            result
        };
        let service = self.clone();
        let worker = job.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                service.run(plan, options, &worker)
            }))
            .unwrap_or_else(|_| Err(error("internal", ui_text!("errors.internalModpackError"))));
            let mut s = service.state.lock().unwrap();
            let mut view = worker.inner.lock().unwrap();
            match result {
                Ok(outcome) => {
                    view.0.state = PackState::Completed;
                    view.0.phase = ui_text!("progress.completed").into();
                    view.0.outcome = Some(outcome);
                }
                Err(e) => {
                    view.0.state = if e.code == "cancelled" && e.residuals.is_empty() {
                        PackState::Cancelled
                    } else {
                        PackState::Failed
                    };
                    view.0.phase = if view.0.state == PackState::Cancelled {
                        ui_text!("progress.cancelled").into()
                    } else {
                        ui_text!("progress.operationFailed").into()
                    };
                    view.0.error = Some(e);
                }
            }
            view.0.current_file = None;
            view.0.total_bytes = None;
            view.0.question = None;
            view.0.revision = view.0.revision.saturating_add(1);
            s.active = None;
            if let Some(r) = s.plans.get_mut(&id) {
                r.last = Instant::now();
            }
            worker.wake.notify_all();
        });
        Ok(job.snapshot())
    }
    fn run(&self, plan: Plan, options: PackExecuteOptions, job: &Job) -> Result<PackOutcome> {
        match (plan, &options) {
            (Plan::Import { archive, pack }, PackExecuteOptions::Import { .. }) => {
                super::import::execute(self, job, archive, pack, options)
            }
            (
                Plan::Export(preview),
                PackExecuteOptions::Export {
                    output_selection, ..
                },
            ) => {
                let tree = preview.tree.lock().unwrap().clone();
                let output = self
                    .selected(output_selection, PackPicker::Output)?
                    .output
                    .expect("输出选择");
                job.phase(PackState::Packing, ui_text!("progress.preparingExport"));
                loop {
                    files::cancelled(&job.cancel)?;
                    let result = tree.execute(
                        &self.online,
                        &options,
                        &output,
                        job,
                        &mut |phase, n, total| {
                            if phase == ui_text!("progress.publishingModpack") {
                                job.phase(PackState::Committing, phase);
                            }
                            job.progress(phase, n, total)
                        },
                        &mut |pack| match job.ask(PackQuestion::Export {
                            warnings: pack.warnings.clone(),
                            files: pack.files.len() as u32,
                            bytes: pack.files.iter().filter_map(|f| f.size).sum(),
                            output: output.path.display().to_string(),
                            overwrite: output.previous.is_some(),
                        })? {
                            PackDecision::Export => {
                                job.phase(
                                    PackState::Packing,
                                    ui_text!("progress.exportingModpack"),
                                );
                                Ok(())
                            }
                            _ => Err(error(
                                "invalidDecision",
                                ui_text!("errors.invalidExportDecision"),
                            )),
                        },
                    );
                    match result {
                        Err(e) if e.retryable || e.code == "forbidden" => {
                            match job.ask(PackQuestion::Files {
                                missing: vec![],
                                errors: vec![e],
                                replaceable_ids: vec![],
                            })? {
                                PackDecision::Retry => {}
                                _ => {
                                    return Err(error(
                                        "invalidDecision",
                                        ui_text!("errors.retryExportInformationQuery"),
                                    ));
                                }
                            }
                        }
                        result => break result,
                    }
                }
            }
            _ => Err(error(
                "invalidState",
                ui_text!("errors.operationAndPlanTypesDiffer"),
            )),
        }
    }
    pub fn snapshot(&self, id: &str) -> Result<PackProgress> {
        Ok(record(&mut self.state.lock().unwrap(), id)?.job.snapshot())
    }
    pub fn respond(&self, id: &str, revision: u32, decision: PackDecision) -> Result<()> {
        record(&mut self.state.lock().unwrap(), id)?
            .job
            .respond(revision, decision)
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.active.as_deref() == Some(id) {
            record(&mut s, id)?.job.stop();
        }
        Ok(())
    }
    pub fn release(&self, id: &str) -> Result<()> {
        let mut s = self.state.lock().unwrap();
        if s.active.as_deref() == Some(id) {
            return Err(error("busy", ui_text!("errors.waitForCleanupToFinish")));
        }
        let removed = s.plans.remove(id);
        drop(s);
        if let Some(record) = removed {
            record.plan.stop_preview();
        }
        Ok(())
    }
    pub fn shutdown(&self) -> Result<()> {
        let job = {
            let mut s = self.state.lock().unwrap();
            s.closing = true;
            for record in s.plans.values() {
                record.plan.stop_preview();
            }
            s.active
                .as_ref()
                .and_then(|id| s.plans.get(id))
                .map(|r| r.job.clone())
        };
        if let Some(job) = job {
            job.stop();
            let result = job
                .wake
                .wait_while(job.inner.lock().unwrap(), |v| {
                    !matches!(
                        v.0.state,
                        PackState::Completed | PackState::Cancelled | PackState::Failed
                    )
                })
                .unwrap();
            if let Some(e) = &result.0.error
                && !e.residuals.is_empty()
            {
                let failure = e.clone();
                drop(result);
                self.state.lock().unwrap().closing = false;
                return Err(failure);
            }
        }
        Ok(())
    }
}
fn record<'a>(state: &'a mut State, id: &str) -> Result<&'a mut Record> {
    let r = state
        .plans
        .get_mut(id)
        .ok_or_else(|| error("stalePlan", ui_text!("errors.planReleased")))?;
    if state.active.as_deref() != Some(id) && r.last.elapsed() >= IDLE {
        return Err(error("stalePlan", ui_text!("errors.planExpired")));
    }
    r.last = Instant::now();
    Ok(r)
}
