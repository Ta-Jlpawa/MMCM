use super::resolve::ResolveContext;
use super::*;
use crate::storage::diagnostics as perf;

impl OnlineService {
    /// 操作界面关闭后等待安全点回退并释放本次会话，不留任务队列。
    pub fn dismiss(&self, id: &str) -> OResult<()> {
        let job = self.jobs.lock().map_err(message)?.get(id).cloned();
        let Some(job) = job else {
            return Ok(());
        };
        job.cancel.store(true, Ordering::SeqCst);
        while job.busy.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if let Some(draft) = job.draft.lock().map_err(message)?.as_ref()
            && let Some(preview) = &draft.preview
        {
            self.library
                .discard_prepared(&preview.id)
                .map_err(message)?;
        }
        let result = cleanup(&job);
        self.jobs.lock().map_err(message)?.remove(id);
        result
    }
    pub fn shutdown(&self) -> OResult<()> {
        let ids: Vec<_> = {
            let jobs = self.jobs.lock().map_err(message)?;
            for job in jobs.values() {
                job.cancel.store(true, Ordering::SeqCst);
            }
            jobs.keys().cloned().collect()
        };
        let mut errors = Vec::new();
        for id in ids {
            if let Err(e) = self.dismiss(&id) {
                errors.push(e.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("\n").into())
        }
    }
    pub fn task(&self, id: &str) -> OResult<OnlineTask> {
        perf::count(&perf::FULL_SNAPSHOTS, 1);
        self.job(id)?
            .view
            .lock()
            .map(|v| {
                let mut snapshot = v.clone();
                snapshot.ui = crate::domain::UiMessage::describe(&v.phase);
                snapshot
            })
            .map_err(message)
    }
    pub fn progress(&self, id: &str) -> OResult<OnlineProgress> {
        perf::count(&perf::PROGRESS_SNAPSHOTS, 1);
        let job = self.job(id)?;
        let view = job.view.lock().map_err(message)?;
        Ok(OnlineProgress {
            ui: crate::domain::UiMessage::describe(&view.phase),
            id: view.id.clone(),
            revision: view.revision,
            state: view.state,
            phase: view.phase.clone(),
            processed: view.processed,
            total: view.total,
            downloaded: view.downloaded,
            download_total: view.download_total,
            downloads_completed: view.downloads_completed,
            downloads_total: view.downloads_total,
        })
    }
    fn job(&self, id: &str) -> OResult<Arc<Job>> {
        self.jobs
            .lock()
            .map_err(message)?
            .get(id)
            .cloned()
            .ok_or(ui_text!("errors.taskNotFound").into())
    }
    pub fn start(&self, request: OnlineRequest) -> OResult<OnlineTask> {
        let mut jobs = self.jobs.lock().map_err(message)?;
        if jobs
            .values()
            .filter(|j| j.busy.load(Ordering::SeqCst))
            .count()
            >= 2
        {
            return Err(CommandError::new(
                "busy",
                ui_text!("errors.previousOperationStillCleaningUpRetryLater"),
            ));
        }
        let id = uid();
        let view = OnlineTask {
            ui: None,
            information_hashes: vec![],
            id: id.clone(),
            revision: 0,
            kind: if matches!(
                request,
                OnlineRequest::LibraryAppend { .. } | OnlineRequest::GroupAppend { .. }
            ) {
                "append"
            } else if matches!(request, OnlineRequest::Copy { .. }) {
                "copy"
            } else {
                "enrich"
            }
            .into(),
            state: OnlineState::Review,
            phase: ui_text!("progress.preparingTask").into(),
            target_name: None,
            environment: None,
            items: vec![],
            warnings: vec![],
            processed: 0,
            total: 0,
            downloaded: 0,
            download_total: 0,
            downloads_completed: 0,
            downloads_total: 0,
            error: None,
            preview: None,
            outcome: None,
        };
        let job = Arc::new(Job {
            view: Mutex::new(view),
            draft: Mutex::new(Some(Draft {
                request,
                rows: vec![],
                target: None,
                source_environment: None,
                target_stamp: String::new(),
                target_identity: String::new(),
                source_identity: None,
                base_revision: 0,
                warnings: vec![],
                blockers: vec![],
                preview: None,
                prepared: BTreeMap::new(),
                mode: AppendStrategy::Compatible,
                allow_network: false,
            })),
            cancel: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            directory: self.paths.data_root().join("online-staging").join(&id),
        });
        jobs.insert(id.clone(), job);
        drop(jobs);
        match self.dispatch(&id, 0, None) {
            Ok(task) => Ok(task),
            Err(error) => {
                self.jobs.lock().map_err(message)?.remove(&id);
                Err(error)
            }
        }
    }
    pub fn act(&self, id: &str, revision: u32, action: OnlineAction) -> OResult<OnlineTask> {
        self.dispatch(id, revision, Some(action))
    }
    fn dispatch(
        &self,
        id: &str,
        revision: u32,
        action: Option<OnlineAction>,
    ) -> OResult<OnlineTask> {
        let jobs = self.jobs.lock().map_err(message)?;
        if jobs
            .values()
            .filter(|j| j.busy.load(Ordering::SeqCst))
            .count()
            >= 2
        {
            return Err(CommandError::new(
                "busy",
                ui_text!("errors.previousOperationStillCleaningUpTryAgain"),
            ));
        }
        let job = jobs
            .get(id)
            .cloned()
            .ok_or(ui_text!("errors.taskNotFound"))?;
        let mut view = job.view.lock().map_err(message)?;
        if view.revision != revision || job.busy.load(Ordering::SeqCst) {
            return Err(CommandError::new(
                "stalePlan",
                ui_text!("errors.taskChangedOrBusyWaitForUpdates"),
            ));
        }
        if job.cancel.load(Ordering::SeqCst)
            || matches!(view.state.as_str(), "completed" | "cancelled")
        {
            return Err(ui_text!("errors.operationEnded").into());
        }
        let running_state = view.state.transition(OnlineState::Running)?;
        let mut draft = job
            .draft
            .lock()
            .map_err(message)?
            .take()
            .ok_or(ui_text!("errors.taskDataUnavailable"))?;
        job.busy.store(true, Ordering::SeqCst);
        drop(jobs);
        view.state = running_state;
        view.phase = ui_text!("progress.processing").into();
        view.error = None;
        view.outcome = None;
        view.preview = None;
        view.downloaded = 0;
        view.download_total = 0;
        view.downloads_completed = 0;
        view.downloads_total = 0;
        view.revision += 1;
        let initial = view.clone();
        drop(view);
        let service = self.clone();
        std::thread::spawn(move || {
            let before_information = service.store().ok().map(|s| s.revision());
            let may_change_information = !matches!(
                action,
                Some(
                    OnlineAction::Choose { .. }
                        | OnlineAction::Search { .. }
                        | OnlineAction::Finish
                )
            );
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                service.run(&job, &mut draft, action)
            }))
            .unwrap_or_else(|_| {
                Err(ui_text!("errors.onlineTaskInterruptedFurtherWritesStopped").into())
            });
            let mut view = job.view.lock().unwrap_or_else(|p| p.into_inner());
            if may_change_information
                && before_information != service.store().ok().map(|s| s.revision())
            {
                view.information_hashes
                    .extend(draft.rows.iter().map(|r| r.public.sha256.clone()));
                view.information_hashes
                    .extend(draft.prepared.values().map(|s| s.file.sha256.clone()));
                view.information_hashes.sort();
                view.information_hashes.dedup();
            } else {
                view.information_hashes.clear();
            }
            view.items = draft.rows.iter().map(|r| r.public.clone()).collect();
            view.warnings = draft.warnings.clone();
            view.warnings.extend(draft.blockers.clone());
            view.preview = draft.preview.clone();
            view.revision += 1;
            match result {
                Ok((state, outcome)) => {
                    view.state = view.state.transition(state).unwrap_or(OnlineState::Failed);
                    view.outcome = outcome;
                    view.phase = if state == "completed" {
                        ui_text!("progress.operationCompleted")
                    } else {
                        ui_text!("progress.reviewTheResults")
                    }
                    .into();
                }
                Err(error) => {
                    view.state = if job.cancel.load(Ordering::SeqCst) {
                        OnlineState::Cancelled
                    } else {
                        OnlineState::Failed
                    };
                    view.error = Some(error);
                    view.phase = ui_text!("progress.operationIncomplete").into();
                }
            }
            if (view.state == "cancelled" || view.state == "completed")
                && let Err(e) = cleanup(&job)
            {
                view.warnings.push(e.to_string());
            }
            if job.cancel.load(Ordering::SeqCst)
                && let Some(preview) = &draft.preview
            {
                let _ = service.library.discard_prepared(&preview.id);
            }
            *job.draft.lock().unwrap_or_else(|p| p.into_inner()) = Some(draft);
            job.busy.store(false, Ordering::SeqCst);
        });
        Ok(initial)
    }
    fn run(
        &self,
        job: &Job,
        draft: &mut Draft,
        action: Option<OnlineAction>,
    ) -> OResult<(OnlineState, Option<LibraryOutcome>)> {
        cancelled(&job.cancel).map_err(message)?;
        if let Some(preview) = draft.preview.take() {
            self.library
                .discard_prepared(&preview.id)
                .map_err(message)?;
        }
        match action {
            Some(OnlineAction::Apply { mode }) => {
                if !matches!(mode.as_str(), "compatible" | "all") {
                    return Err(ui_text!("errors.invalidAdditionPlan").into());
                }
                draft.mode = mode;
                self.prepare(job, draft)?;
                if draft.preview.is_none() {
                    return Err(ui_text!("errors.fileDetailsChangedCancelAndSelectAgain").into());
                }
                return self.commit(job, draft, true);
            }
            Some(OnlineAction::Finish) => {
                if draft.target.is_some() {
                    return Err(ui_text!("errors.copyPendingCancelToFinish").into());
                }
                return Ok((OnlineState::Completed, None));
            }
            None => self.initialize(job, draft)?,
            Some(OnlineAction::Find) => {
                draft.allow_network = true;
                if draft.target.is_some() {
                    self.find_all(job, draft)?;
                } else {
                    if let OnlineRequest::Enrich { refresh, .. } = &mut draft.request {
                        *refresh = true;
                    }
                    draft.rows.clear();
                    self.initialize(job, draft)?;
                }
            }
            Some(OnlineAction::Search {
                item_id,
                query,
                platform,
            }) => {
                if query.trim().is_empty() || query.len() > 200 {
                    return Err(ui_text!("errors.enterAValidSearchTerm").into());
                }
                let projects = self
                    .provider_for(platform)?
                    .search(query.trim(), &job.cancel)
                    .map_err(message)?;
                row_mut(draft, &item_id)?.public.projects = projects;
            }
            Some(OnlineAction::Bind { item_id, project }) => {
                let store = self.store()?;
                draft.allow_network = true;
                let resolved = self
                    .provider_for(project.platform)?
                    .project(&project.project_id, &job.cancel)
                    .map_err(message)?;
                if resolved.platform != project.platform || resolved.id != project.project_id {
                    return Err(ui_text!("errors.platformReturnedADifferentProject").into());
                }
                store.put(
                    &project_key(project.platform, &project.project_id),
                    &resolved,
                )?;
                let row = row_mut(draft, &item_id)?;
                store.bind(&row.public.sha256, Some(&project))?;
                row.source_policy = SourcePolicy::Platform {
                    platform: project.platform,
                    project_id: Some(project.project_id.clone()),
                    file_id: None,
                };
                row.pin = None;
                row.project = Some(project);
                row.public.projects.clear();
                row.public.error = None;
                row.public.message = ui_text!("backend.projectLinkedRefreshFileInformation").into();
                row.public.info = store.info(&row.public.sha256);
                if let Some(info) = row.public.info.as_mut() {
                    info.project = Some(resolved);
                    store.put_info(info)?;
                }
                if let Some(target) = draft.target.clone() {
                    let mut context = ResolveContext::new(self)?;
                    self.resolve_row(
                        job,
                        row_mut(draft, &item_id)?,
                        &target.environment,
                        false,
                        &mut context,
                    )?;
                }
            }
            Some(OnlineAction::Unbind { item_id }) => {
                let store = self.store()?;
                let row = row_mut(draft, &item_id)?;
                store.bind(&row.public.sha256, None)?;
                row.source_policy = SourcePolicy::Auto;
                row.pin = None;
                row.public.projects.clear();
                row.public.error = None;
                row.public.message = ui_text!("backend.projectLinkedRefreshFileInformation").into();
                row.public.info = store.info(&row.public.sha256);
                row.project = row.public.info.as_ref().and_then(|i| i.project_ref());
                row.public.selected = None;
                row.options.retain(|_, c| c.public.origin == "original");
                row.public.candidates.clear();
                if let Some(target) = draft.target.clone() {
                    let mut context = ResolveContext::new(self)?;
                    self.resolve_row(
                        job,
                        row_mut(draft, &item_id)?,
                        &target.environment,
                        false,
                        &mut context,
                    )?;
                }
            }
            Some(OnlineAction::Source { item_id, source }) => {
                if let SourcePolicy::Platform {
                    project_id,
                    file_id,
                    ..
                } = &source
                {
                    if file_id.is_some() && project_id.is_none() {
                        return Err(ui_text!("errors.pinnedFilesRequireAProject").into());
                    }
                    if project_id.iter().chain(file_id).any(|s| {
                        s.is_empty()
                            || s.len() > 100
                            || !s
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                    }) {
                        return Err(ui_text!("errors.invalidSourceID").into());
                    }
                }
                let row = row_mut(draft, &item_id)?;
                row.pin = match &source {
                    SourcePolicy::Platform { file_id, .. } => file_id.clone(),
                    _ => None,
                };
                row.source_policy = source;
                row.public.selected = None;
                row.project = None;
                row.options.retain(|_, c| c.public.origin == "original");
                row.public.candidates.clear();
                if let Some(target) = draft.target.clone() {
                    let mut context = ResolveContext::new(self)?;
                    self.resolve_row(
                        job,
                        row_mut(draft, &item_id)?,
                        &target.environment,
                        false,
                        &mut context,
                    )?;
                }
            }
            Some(OnlineAction::Choose {
                item_id,
                candidate_id,
            }) => {
                let row = row_mut(draft, &item_id)?;
                if candidate_id
                    .as_ref()
                    .is_some_and(|id| !row.options.contains_key(id))
                {
                    return Err(ui_text!("errors.candidateExpired").into());
                }
                row.public.selected = candidate_id;
                update_status(row);
            }
        }
        Ok((OnlineState::Review, None))
    }
    fn initialize(&self, job: &Job, draft: &mut Draft) -> OResult<()> {
        let state = self.library.catalog_snapshot().map_err(message)?;
        draft.base_revision = state.revision;
        let (instance, files, refresh) = match &draft.request {
            OnlineRequest::GroupAppend { target_id, .. }
            | OnlineRequest::LibraryAppend { target_id, .. } => {
                let target = find_instance(&state, target_id).map_err(message)?.clone();
                if !target.environment.loader.supports_mods()
                    || target
                        .environment
                        .minecraft_version
                        .as_ref()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    return Err(ui_text!("errors.setAMinecraftVersionAndSupportedLoader").into());
                }
                draft.target_stamp = inventory_stamp(&target).map_err(message)?;
                draft.target_identity = target_identity(&target)?;
                let mut view = job.view.lock().map_err(message)?;
                view.target_name = Some(target.name.clone());
                view.environment = Some(target.environment.clone());
                drop(view);
                draft.target = Some(target);
                let file_ids = match &draft.request {
                    OnlineRequest::LibraryAppend { file_ids, .. } => file_ids.clone(),
                    OnlineRequest::GroupAppend { group_id, .. } => state
                        .groups
                        .iter()
                        .find(|g| &g.id == group_id)
                        .ok_or(ui_text!("errors.modGroupNotFound"))?
                        .entries
                        .iter()
                        .map(|e| e.file_id.clone())
                        .collect(),
                    _ => unreachable!(),
                };
                (None, file_ids, false)
            }
            OnlineRequest::Enrich {
                instance_id,
                files,
                refresh,
            } => (instance_id.clone(), files.clone(), *refresh),
            OnlineRequest::Copy {
                source_id,
                target_id,
                paths,
            } => {
                if source_id == target_id {
                    return Err(ui_text!("errors.chooseADifferentTargetInstance").into());
                }
                let source = find_instance(&state, source_id).map_err(message)?;
                let target = find_instance(&state, target_id).map_err(message)?.clone();
                if resolve_directory(Path::new(&source.mods_directory)).map_err(message)?
                    == resolve_directory(Path::new(&target.mods_directory)).map_err(message)?
                {
                    return Err(ui_text!("errors.sourceAndDestinationShareAModsFolder").into());
                }
                if !target.environment.loader.supports_mods()
                    || target
                        .environment
                        .minecraft_version
                        .as_ref()
                        .is_none_or(|v| v.trim().is_empty())
                {
                    return Err(ui_text!("errors.setAMinecraftVersionAndSupportedLoader").into());
                }
                draft.source_environment = Some(source.environment.clone());
                draft.source_identity = Some(target_identity(source)?);
                draft.target_stamp = inventory_stamp(&target).map_err(message)?;
                draft.target_identity = target_identity(&target)?;
                let mut view = job.view.lock().map_err(message)?;
                view.target_name = Some(target.name.clone());
                view.environment = Some(target.environment.clone());
                drop(view);
                draft.target = Some(target);
                (Some(source_id.clone()), paths.clone(), false)
            }
        };
        let store = self.store()?;
        let selected =
            if files.is_empty() && matches!(draft.request, OnlineRequest::GroupAppend { .. }) {
                Vec::new()
            } else {
                self.selected_sources(instance.as_deref(), &files, &state, &store)?
            };
        job.view.lock().map_err(message)?.total = selected.len() as u32;
        for mut source in selected {
            if let OnlineRequest::GroupAppend { group_id, .. } = &draft.request {
                source.enabled = state
                    .groups
                    .iter()
                    .find(|g| &g.id == group_id)
                    .and_then(|g| g.entries.iter().find(|e| e.file_id == source.file.id))
                    .ok_or(ui_text!("errors.groupMembersChanged"))?
                    .enabled;
            }
            if let Some(existing) = draft
                .rows
                .iter()
                .find(|r| r.public.sha256 == source.file.sha256)
            {
                if existing.public.enabled != source.enabled {
                    return Err(
                        ui_text!("errors.identicalContentHasConflictingStatesSelectOne").into(),
                    );
                }
                continue;
            }
            cancelled(&job.cancel).map_err(message)?;
            let mut info = store.info(&source.file.sha256);
            let mut error = None;
            if draft.target.is_none() {
                match self.exact_info(&source, refresh, &job.cancel, &store) {
                    Ok(i) => info = i,
                    Err(e) => error = Some(e),
                }
            }
            let compatible = draft
                .target
                .as_ref()
                .and_then(|t| support(&source.file, &t.environment, info.as_ref()));
            let version = declared_version(&source.file.mods);
            let id = source.file.sha256.clone();
            let candidate = Candidate {
                public: OnlineCandidate {
                    platform: None,
                    id: format!("original:{id}"),
                    name: source.file.name.clone(),
                    version: version.clone(),
                    channel: info
                        .as_ref()
                        .and_then(|i| i.exact.as_ref())
                        .map(|v| v.channel.clone())
                        .unwrap_or("unknown".into()),
                    origin: "original".into(),
                    comparable: version_key_for_sort(&version).is_some(),
                    bytes: fs::metadata(&source.path).map_err(message)?.len(),
                },
                source: Some(source.clone()),
                remote: None,
                support: compatible,
            };
            let public = OnlineItem {
                error: error.clone(),
                id: id.clone(),
                name: self
                    .store()?
                    .information(&source.file.sha256, &source.file.mods)?
                    .display
                    .name,
                sha256: id,
                mods: source.file.mods.clone(),
                enabled: source.enabled,
                dependency: false,
                status: if compatible == Some(true) {
                    OnlineItemState::Compatible
                } else {
                    OnlineItemState::Unresolved
                },
                message: error.map(|e| e.to_string()).unwrap_or_else(|| {
                    if draft.target.is_none() {
                        if info.as_ref().is_some_and(|i| i.exact.is_some()) {
                            ui_text!("backend.linkedToASpecificPlatformFile")
                        } else {
                            ui_text!("backend.ambiguousMatchSearchAndConfirmProject")
                        }
                    } else if compatible == Some(true) {
                        ui_text!("backend.originalCompatibleKeepingThisVersion")
                    } else {
                        ui_text!("backend.compatibilityUnknownOrUnsupportedFindACompatible")
                    }
                    .into()
                }),
                info: info.clone(),
                projects: vec![],
                candidates: vec![candidate.public.clone()],
                selected: if compatible == Some(true) {
                    Some(candidate.public.id.clone())
                } else {
                    None
                },
            };
            draft.rows.push(Row {
                public,
                original: Some(source),
                options: BTreeMap::from([(candidate.public.id.clone(), candidate)]),
                source_policy: info
                    .as_ref()
                    .filter(|i| i.manual)
                    .and_then(|i| i.project_ref())
                    .map(|p| SourcePolicy::Platform {
                        platform: p.platform,
                        project_id: Some(p.project_id),
                        file_id: None,
                    })
                    .unwrap_or_default(),
                project: info.and_then(|i| i.project_ref()),
                pin: None,
            });
            publish_row(
                job,
                draft.rows.last().expect("刚添加项目"),
                draft.rows.len() - 1,
            )?;
        }
        if draft.target.is_none() {
            self.prefetch_projects(&mut draft.rows, &store, &job.cancel)?;
        }
        Ok(())
    }
    fn commit(
        &self,
        job: &Job,
        draft: &mut Draft,
        force: bool,
    ) -> OResult<(OnlineState, Option<LibraryOutcome>)> {
        if !draft.blockers.is_empty() {
            return Err(draft.blockers.join("\n").into());
        }
        let preview = draft
            .preview
            .as_ref()
            .ok_or(ui_text!("errors.prepareFilesFirst"))?;
        cancelled(&job.cancel).map_err(message)?;
        job.view.lock().map_err(message)?.phase =
            ui_text!("progress.writingAndVerifyingCancellingAttemptsRollback").into();
        let result = self
            .library
            .execute_prepared(&preview.id, force, &job.cancel)
            .map_err(message)?;
        if !result.success {
            job.view.lock().map_err(message)?.error = Some(CommandError::new(
                if result.residual_directory.is_some() {
                    "rollbackIncomplete"
                } else {
                    "rolledBack"
                },
                result.message.clone(),
            ));
            if result.residual_directory.is_none() {
                cleanup(job)?;
                draft.prepared.clear();
                for row in &mut draft.rows {
                    for c in row.options.values_mut().filter(|c| c.remote.is_some()) {
                        c.source = None;
                    }
                }
            }
            return Ok((OnlineState::Failed, Some(result)));
        }
        Ok((OnlineState::Completed, Some(result)))
    }
    fn verify_source(&self, draft: &Draft) -> OResult<()> {
        if let OnlineRequest::LibraryAppend { file_ids, .. } = &draft.request {
            let state = self.library.catalog_snapshot().map_err(message)?;
            for id in file_ids {
                let file = find_file(&state, id).map_err(message)?;
                let path = self
                    .library
                    .resolve_library_file(&state, id)
                    .map_err(message)?;
                if !draft
                    .rows
                    .iter()
                    .filter_map(|r| r.original.as_ref())
                    .any(|s| s.file.sha256 == file.sha256 && s.path == path)
                {
                    return Err(ui_text!("errors.libraryFileOrLocationChangedSelectAgain").into());
                }
            }
        }
        if let OnlineRequest::GroupAppend { group_id, .. } = &draft.request {
            let state = self.library.catalog_snapshot().map_err(message)?;
            let group = state
                .groups
                .iter()
                .find(|g| &g.id == group_id)
                .ok_or(ui_text!("errors.modGroupRemoved"))?;
            if group.entries.len() != draft.rows.len()
                || group.entries.iter().any(|e| {
                    !draft
                        .rows
                        .iter()
                        .filter_map(|r| r.original.as_ref())
                        .any(|r| {
                            r.file.id == e.file_id
                                && r.enabled == e.enabled
                                && state
                                    .files
                                    .iter()
                                    .any(|f| f.id == e.file_id && f.sha256 == r.file.sha256)
                        })
                })
            {
                return Err(ui_text!("errors.groupChangedSelectAgain").into());
            }
        }
        if let OnlineRequest::Copy { source_id, .. } = &draft.request {
            let state = self.library.catalog_snapshot().map_err(message)?;
            let source = find_instance(&state, source_id).map_err(message)?;
            if Some(target_identity(source)?) != draft.source_identity
                || serde_json::to_value(&source.environment).map_err(message)?
                    != serde_json::to_value(&draft.source_environment).map_err(message)?
            {
                return Err(ui_text!("errors.sourceFolderOrEnvironmentChangedRestartCopy").into());
            }
        }
        for source in draft.rows.iter().filter_map(|r| r.original.as_ref()) {
            if hash_if_exists(&source.path).map_err(message)?.as_deref()
                != Some(&source.file.sha256)
            {
                return Err(ui_text!("errors.sourceFileChangedCancelAndSelectAgain").into());
            }
        }
        Ok(())
    }
    fn prepare(&self, job: &Job, draft: &mut Draft) -> OResult<bool> {
        let store = self.store()?;
        if draft.target.is_none() {
            return Err(ui_text!("errors.metadataTaskHasNoCopyDestination").into());
        }
        if !draft.blockers.is_empty() {
            return Err(draft.blockers.join("\n").into());
        }
        self.verify_source(draft)?;
        let pending: BTreeSet<_> = draft
            .rows
            .iter()
            .filter_map(|row| selected_candidate(row, &draft.mode))
            .filter(|c| {
                c.remote.is_some()
                    && c.source.is_none()
                    && !draft.prepared.contains_key(&c.public.id)
            })
            .map(|c| c.public.id.clone())
            .collect();
        job.view.lock().map_err(message)?.downloads_total = pending.len() as u32;
        let mut desired = Vec::new();
        let mut changed = false;
        let mut skipped = Vec::new();
        let rows = draft.rows.clone();
        for row in rows {
            cancelled(&job.cancel).map_err(message)?;
            let selected = selected_candidate(&row, &draft.mode);
            let Some(candidate) = selected else {
                if !row.public.dependency {
                    skipped.push(row.public.name);
                }
                continue;
            };
            let mut source = if let Some(s) = &candidate.source {
                s.clone()
            } else if let Some(prepared) = draft.prepared.get(&candidate.public.id) {
                prepared.clone()
            } else {
                let (version, file) = candidate
                    .remote
                    .as_ref()
                    .ok_or(ui_text!("errors.candidateHasNoSource"))?;
                if !file.digest().valid() {
                    return Err(CommandError::new(
                        "checksumUnavailable",
                        ui_text!("errors.missingVerificationDataCannotDownload"),
                    ));
                }
                crate::storage::game_paths::validate_relative(Path::new(&file.filename))
                    .map_err(message)?;
                if Path::new(&file.filename).components().count() != 1
                    || !file.filename.to_ascii_lowercase().ends_with(".jar")
                {
                    return Err(ui_text!("errors.invalidPlatformFileName").into());
                }
                let dir = job.directory.join(format!(
                    "{}-{}",
                    version.platform.key(),
                    file.digest().value
                ));
                fs::create_dir_all(&dir).map_err(message)?;
                let path = dir.join(&file.filename);
                if path.exists() {
                    fs::remove_file(&path).map_err(message)?;
                }
                {
                    let mut view = job.view.lock().map_err(message)?;
                    view.phase = format!(ui_text!("progress.downloading"), name = file.filename);
                    view.downloaded = 0;
                    view.download_total = file.size;
                }
                let mut published =
                    std::time::Instant::now() - std::time::Duration::from_millis(100);
                let download = self.download_file(
                    &version.reference(),
                    file,
                    &path,
                    &job.cancel,
                    &mut |done, total| {
                        if done != 0
                            && done != total
                            && published.elapsed() < std::time::Duration::from_millis(100)
                        {
                            return;
                        }
                        published = std::time::Instant::now();
                        if let Ok(mut view) = job.view.lock() {
                            view.download_total = if total > 0 { total } else { file.size };
                            view.downloaded = done.min(view.download_total);
                        }
                    },
                );
                if let Err(error) = download {
                    if matches!(error.code.as_str(), "sourcesUnavailable" | "sourceDisabled") {
                        let missing = row_mut(draft, &row.public.id)?;
                        missing.public.status = OnlineItemState::Unresolved;
                        missing.public.message =
                            ui_text!("errors.missingModRetryOrChooseAnotherVersion").into();
                        missing.public.error = Some(error.clone());
                    }
                    return Err(error);
                }
                let (hash, mods, issues) =
                    read_verified_download(&path, &file.digest(), &job.cancel).inspect_err(
                        |_| {
                            let _ = fs::remove_file(&path);
                        },
                    )?;
                {
                    let downloaded = row_mut(draft, &row.public.id)?;
                    if downloaded.public.error.as_ref().is_some_and(|e| {
                        matches!(e.code.as_str(), "sourcesUnavailable" | "sourceDisabled")
                    }) {
                        downloaded.public.error = None;
                        downloaded.public.message =
                            ui_text!("backend.downloadedAndVerified").into();
                        update_status(downloaded);
                    }
                    let mut view = job.view.lock().map_err(message)?;
                    view.downloaded = view.download_total;
                    view.downloads_completed += 1;
                }
                let info = FileOnlineInfo {
                    platform: version.platform,
                    sha256: hash.clone(),
                    display: None,
                    project_id: Some(version.project_id.clone()),
                    project: self.project_info(
                        &ProjectRef {
                            platform: version.platform,
                            project_id: version.project_id.clone(),
                        },
                        &job.cancel,
                        &store,
                    ),
                    manual: false,
                    exact: Some(version.clone()),
                    updated_at: now(),
                };
                store.put_info(&info)?;
                let source = Source {
                    file: LibraryFile {
                        id: hash.clone(),
                        name: file.filename.clone(),
                        sha256: hash,
                        mods,
                        issues,
                        missing: false,
                    },
                    path,
                    enabled: row.public.enabled,
                };
                draft
                    .prepared
                    .insert(candidate.public.id.clone(), source.clone());
                source
            };
            source.enabled = row.public.enabled;
            if candidate.remote.is_some() {
                if declared_version(&source.file.mods) != candidate.public.version {
                    draft.warnings.push(format!(
                        ui_text!("errors.platformVersionJARDeclaresPleaseReview"),
                        file = row.public.name,
                        platform = candidate.public.version,
                        version = declared_version(&source.file.mods)
                    ));
                    changed = true;
                }
                if row
                    .original
                    .as_ref()
                    .is_some_and(|old| ids(&old.file.mods) != ids(&source.file.mods))
                {
                    draft.warnings.push(format!(
                        ui_text!("errors.topLevelModIDChangedReviewReplacement"),
                        file = row.public.name
                    ));
                    changed = true;
                }
                if let Some(actual) = draft
                    .rows
                    .iter_mut()
                    .find(|r| r.public.id == row.public.id)
                    .and_then(|r| {
                        r.public
                            .selected
                            .as_ref()
                            .and_then(|id| r.options.get_mut(id))
                    })
                {
                    actual.source = Some(source.clone());
                }
            }
            if candidate.support == Some(true)
                && support(
                    &source.file,
                    &draft.target.as_ref().expect("目标已检查").environment,
                    store.info(&source.file.sha256).as_ref(),
                ) != Some(true)
            {
                changed = true;
                draft.warnings.push(format!(
                    ui_text!("errors.compatibilityUncertainAfterPreparationReviewDeclarations"),
                    file = source.file.name
                ));
            }
            desired.push(source);
        }

        self.verify_source(draft)?;
        let dependency_only = draft
            .rows
            .iter()
            .filter(|r| r.public.dependency)
            .filter_map(|r| selected_candidate(r, &draft.mode))
            .filter_map(|c| c.source.as_ref())
            .map(|s| s.file.sha256.clone())
            .collect();
        let mut compatibility = Vec::new();
        for row in draft.rows.iter().filter(|r| !r.public.dependency) {
            if selected_candidate(row, &draft.mode).is_some_and(|c| c.support != Some(true)) {
                compatibility.push(format!(
                    ui_text!("errors.keepingOriginalDespiteIncompatibleOrUnknownEnvironment"),
                    file = row.public.name
                ));
            }
        }
        for row in draft
            .rows
            .iter()
            .filter(|r| r.public.dependency && r.public.selected.is_none())
        {
            compatibility.push(format!(
                ui_text!("errors.missingRequiredDirectDependencyUnavailableOrNot"),
                name = row.public.name
            ));
        }
        let (preview, replaces) = self
            .library
            .prepare_append(AppendPreparation {
                target_id: draft.target.as_ref().expect("目标已检查").id.clone(),
                base_revision: draft.base_revision,
                target_stamp: draft.target_stamp.clone(),
                target_identity: draft.target_identity.clone(),
                originals: draft
                    .rows
                    .iter()
                    .filter_map(|r| r.original.clone())
                    .collect(),
                desired,
                dependency_only,
                warnings: draft.warnings.clone(),
                blockers: draft.blockers.clone(),
                compatibility,
                skipped,
                record_kind: match draft.request {
                    OnlineRequest::GroupAppend { .. } => "group",
                    OnlineRequest::Copy { .. } => "copy",
                    _ => "library",
                }
                .into(),
            })
            .map_err(message)?;
        draft.preview = Some(preview);
        changed |= replaces;
        Ok(changed)
    }
}
fn row_mut<'a>(draft: &'a mut Draft, id: &str) -> OResult<&'a mut Row> {
    draft
        .rows
        .iter_mut()
        .find(|r| r.public.id == id)
        .ok_or(ui_text!("errors.projectChanged").into())
}
pub(super) fn publish_row(job: &Job, row: &Row, index: usize) -> OResult<()> {
    let mut view = job.view.lock().map_err(message)?;
    if index < view.items.len() {
        view.items[index] = row.public.clone();
    } else {
        view.items.push(row.public.clone());
    }
    view.processed = (index + 1) as u32;
    Ok(())
}
fn cleanup(job: &Job) -> OResult<()> {
    if job.directory.exists() {
        let _verified = GameDirectory::open(&job.directory).map_err(message)?;
        fs::remove_dir_all(&job.directory).map_err(message)?;
    }
    Ok(())
}
pub(super) fn selected_candidate<'a>(row: &'a Row, mode: &str) -> Option<&'a Candidate> {
    if let Some(id) = &row.public.selected {
        let c = row.options.get(id)?;
        if row.public.dependency || c.support == Some(true) || mode == "all" {
            return Some(c);
        }
        return None;
    }
    if mode == "all" && !row.public.dependency {
        row.options.values().find(|c| c.public.origin == "original")
    } else {
        None
    }
}
pub(super) fn update_status(row: &mut Row) {
    row.public.status = match row
        .public
        .selected
        .as_ref()
        .and_then(|id| row.options.get(id))
        .and_then(|c| c.support)
    {
        Some(true) => OnlineItemState::Compatible,
        Some(false) => OnlineItemState::Incompatible,
        None => OnlineItemState::Unresolved,
    };
}
