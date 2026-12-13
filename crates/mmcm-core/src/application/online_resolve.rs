use super::tasks::{publish_row, update_status};
use super::*;

pub(super) struct ResolveContext {
    catalog: LibraryCatalog,
    store: OnlineStore,
    information: BTreeMap<String, FileOnlineInfo>,
    platform_information: BTreeMap<(ModPlatform, String), FileOnlineInfo>,
    projects: BTreeMap<ProjectRef, BTreeSet<usize>>,
    identities: BTreeMap<BTreeSet<String>, BTreeSet<usize>>,
    hashes: BTreeMap<String, Vec<usize>>,
}
impl ResolveContext {
    pub(super) fn new(service: &OnlineService) -> OResult<Self> {
        let catalog = service.library.catalog_snapshot().map_err(message)?;
        let store = service.store()?;
        let information = store.info_many(
            &catalog
                .files
                .iter()
                .map(|f| f.sha256.clone())
                .collect::<Vec<_>>(),
        )?;
        let keys: Vec<_> = catalog
            .files
            .iter()
            .flat_map(|f| {
                [ModPlatform::Modrinth, ModPlatform::Curseforge]
                    .map(|p| format!("platform-file:{}:{}", p.key(), f.sha256))
            })
            .collect();
        let mut platform_information: BTreeMap<_, _> = store
            .get_many::<FileOnlineInfo>(&keys)?
            .into_values()
            .map(|i| ((i.platform, i.sha256.clone()), i))
            .collect();
        for info in information.values() {
            platform_information
                .entry((info.platform, info.sha256.clone()))
                .or_insert_with(|| info.clone());
        }
        let mut context = Self {
            catalog,
            store,
            information,
            platform_information,
            projects: BTreeMap::new(),
            identities: BTreeMap::new(),
            hashes: BTreeMap::new(),
        };
        for (index, file) in context.catalog.files.iter().enumerate() {
            context
                .identities
                .entry(ids(&file.mods))
                .or_default()
                .insert(index);
            context
                .hashes
                .entry(file.sha256.clone())
                .or_default()
                .push(index);
            for platform in [ModPlatform::Modrinth, ModPlatform::Curseforge] {
                if let Some(project) = context
                    .platform_information
                    .get(&(platform, file.sha256.clone()))
                    .and_then(|i| i.project_ref())
                {
                    context.projects.entry(project).or_default().insert(index);
                }
            }
        }
        Ok(context)
    }
    fn update(&mut self, hash: &str, info: Option<FileOnlineInfo>) {
        if let Some(info) = info {
            self.platform_information
                .insert((info.platform, hash.into()), info.clone());
            if let Some(project) = info.project_ref() {
                self.projects
                    .entry(project.clone())
                    .or_default()
                    .extend(self.hashes.get(hash).into_iter().flatten());
            }
            self.information.insert(hash.into(), info);
        }
    }
}

impl OnlineService {
    pub(super) fn find_all(&self, job: &Job, draft: &mut Draft) -> OResult<()> {
        let target = draft
            .target
            .as_ref()
            .ok_or(ui_text!("errors.notAnInstanceCopyTask"))?
            .clone();
        let mut context = ResolveContext::new(self)?;
        for index in 0..draft.rows.len() {
            if draft.rows[index].public.dependency
                || draft.rows[index]
                    .public
                    .selected
                    .as_ref()
                    .and_then(|id| draft.rows[index].options.get(id))
                    .is_some_and(|c| c.public.origin == "original" && c.support == Some(true))
            {
                continue;
            }
            cancelled(&job.cancel).map_err(message)?;
            let result = self.resolve_row(
                job,
                &mut draft.rows[index],
                &target.environment,
                false,
                &mut context,
            );
            if let Err(error) = result {
                draft.rows[index].public.error = Some(error.clone());
                draft.rows[index].public.status = OnlineItemState::QueryFailed;
                draft.rows[index].public.message = error.to_string();
            }
            publish_row(job, &draft.rows[index], index)?;
        }
        self.prefetch_projects(&mut draft.rows, &context.store, &job.cancel)?;
        Ok(())
    }
    fn library_candidates(
        &self,
        row: &Row,
        env: &InstanceEnvironment,
        context: &ResolveContext,
    ) -> OResult<Vec<Candidate>> {
        let state = &context.catalog;
        let mut candidates = Vec::new();
        let mut matching = BTreeSet::<usize>::new();
        if let Some(original) = &row.original
            && let Some(found) = context.identities.get(&ids(&original.file.mods))
        {
            matching.extend(found);
        }
        if let Some(project) = &row.project
            && let Some(found) = context.projects.get(project)
        {
            matching.extend(found);
        }
        for index in matching {
            let file = &state.files[index];
            if file.missing {
                continue;
            }
            let required_platform =
                row.project
                    .as_ref()
                    .map(|p| p.platform)
                    .or(match row.source_policy {
                        SourcePolicy::Platform { platform, .. } => Some(platform),
                        _ => None,
                    });
            let info = if let Some(platform) = required_platform {
                context
                    .platform_information
                    .get(&(platform, file.sha256.clone()))
            } else {
                context.information.get(&file.sha256)
            };
            let project = info.as_ref().and_then(|i| i.project_ref());
            if row.pin.as_ref().is_some_and(|pin| {
                info.as_ref()
                    .and_then(|i| i.exact.as_ref())
                    .is_none_or(|v| v.version_id != *pin)
            }) {
                continue;
            }
            let same = match (&row.project, &project) {
                (Some(source), Some(candidate)) => source == candidate,
                (None, None) => row.original.as_ref().is_some_and(|original| {
                    let a = ids(&original.file.mods);
                    !a.is_empty() && a == ids(&file.mods)
                }),
                _ => row
                    .original
                    .as_ref()
                    .is_some_and(|original| original.file.sha256 == file.sha256),
            };
            let constrained = match &row.source_policy {
                SourcePolicy::Auto => true,
                SourcePolicy::Platform {
                    platform,
                    project_id,
                    file_id,
                } => info.is_some_and(|i| {
                    i.platform == *platform
                        && project_id
                            .as_ref()
                            .is_none_or(|id| i.project_id.as_ref() == Some(id))
                        && file_id
                            .as_ref()
                            .is_none_or(|id| i.exact.as_ref().is_some_and(|v| v.version_id == *id))
                }),
            };
            if !same || !constrained || support(file, env, info) != Some(true) {
                continue;
            }
            let path = self
                .library
                .resolve_library_file(state, &file.id)
                .map_err(message)?;
            if !path.is_file() {
                continue;
            }
            let version = declared_version(&file.mods);
            let bytes = fs::metadata(&path).map_err(message)?.len();
            candidates.push(Candidate {
                public: OnlineCandidate {
                    platform: info.map(|i| i.platform),
                    id: format!("library:{}:{}", file.sha256, file.id),
                    name: file.name.clone(),
                    version: version.clone(),
                    channel: info
                        .as_ref()
                        .and_then(|i| i.exact.as_ref())
                        .map(|v| v.channel.clone())
                        .unwrap_or("unknown".into()),
                    origin: "library".into(),
                    comparable: version_key_for_sort(&version).is_some(),
                    bytes,
                },
                source: Some(Source {
                    file: file.clone(),
                    path,
                    enabled: row.public.enabled,
                }),
                remote: None,
                support: Some(true),
            });
        }
        sort_candidates(&mut candidates);
        Ok(candidates)
    }
    pub(super) fn resolve_row(
        &self,
        job: &Job,
        row: &mut Row,
        env: &InstanceEnvironment,
        refresh: bool,
        context: &mut ResolveContext,
    ) -> OResult<()> {
        let mut query_warning = None;
        row.public.error = None;
        row.public.selected = None;
        row.public.candidates.clear();
        row.options.retain(|_, c| c.public.origin == "original");
        if let Some(source) = &row.original {
            if let Some(binding) = context.store.binding(&source.file.sha256)
                && matches!(row.source_policy, SourcePolicy::Auto)
            {
                row.source_policy = SourcePolicy::Platform {
                    platform: binding.platform,
                    project_id: Some(binding.project_id),
                    file_id: None,
                };
            }
            row.public.info = context.store.info(&source.file.sha256);
            if matches!(row.source_policy, SourcePolicy::Auto)
                && support(&source.file, env, row.public.info.as_ref()) == Some(true)
            {
                if let Some(c) = row
                    .options
                    .values_mut()
                    .find(|c| c.public.origin == "original")
                {
                    c.support = Some(true);
                    row.public.selected = Some(c.public.id.clone());
                }
                row.public.status = OnlineItemState::Compatible;
                row.public.message =
                    ui_text!("backend.originalCompatibleKeepingThisVersion").into();
                return Ok(());
            }
        }
        let mut candidates = self.library_candidates(row, env, context)?;
        let settings = self.download_sources();
        let platforms = match &row.source_policy {
            SourcePolicy::Auto => [ModPlatform::Modrinth, ModPlatform::Curseforge]
                .into_iter()
                .filter(|platform| settings.allows(*platform))
                .collect(),
            SourcePolicy::Platform { platform, .. } => vec![*platform],
        };
        let mut identified = false;
        if candidates.is_empty() {
            if platforms.is_empty() {
                return Err(CommandError::new(
                    "sourceDisabled",
                    ui_text!("errors.enableADownloadSourceInSettings"),
                ));
            }
            for platform in platforms {
                cancelled(&job.cancel).map_err(message)?;
                row.project = match &row.source_policy {
                    SourcePolicy::Platform {
                        project_id: Some(id),
                        ..
                    } => Some(ProjectRef {
                        platform,
                        project_id: id.clone(),
                    }),
                    _ => None,
                };
                if let Some(source) = &row.original {
                    let info = if row.project.is_some() {
                        context.store.platform_info(&source.file.sha256, platform)
                    } else {
                        self.exact_info_on(source, platform, refresh, &job.cancel, &context.store)?
                    };
                    if row.project.is_none() {
                        row.project = info.as_ref().and_then(|i| i.project_ref());
                    }
                    row.public.info = info.clone();
                    context.update(&source.file.sha256, info);
                }
                let Some(project) = row.project.clone() else {
                    continue;
                };
                identified = true;
                if let Some(source) = &row.original
                    && support(&source.file, env, row.public.info.as_ref()) == Some(true)
                    && row
                        .public
                        .info
                        .as_ref()
                        .and_then(|i| i.project_ref())
                        .as_ref()
                        == Some(&project)
                    && row.pin.as_ref().is_none_or(|pin| {
                        row.public
                            .info
                            .as_ref()
                            .and_then(|i| i.exact.as_ref())
                            .is_some_and(|v| v.version_id == *pin)
                    })
                {
                    if let Some(c) = row
                        .options
                        .values_mut()
                        .find(|c| c.public.origin == "original")
                    {
                        c.support = Some(true);
                        row.public.selected = Some(c.public.id.clone());
                    }
                    row.public.status = OnlineItemState::Compatible;
                    row.public.message =
                        ui_text!("backend.originalCompatibilityVerifiedKeepingThisVersion").into();
                    return Ok(());
                }
                candidates = self.library_candidates(row, env, context)?;
                if !candidates.is_empty() {
                    break;
                }
                let provider = self.provider_for(platform)?;
                provider.ensure_available().map_err(message)?;
                let mc = env
                    .minecraft_version
                    .as_deref()
                    .ok_or(ui_text!("errors.missingTargetMinecraftVersion"))?;
                let key = format!(
                    "versions:{}:{}:{mc}:{}:{}:{}",
                    platform.key(),
                    project.project_id,
                    loader_name(env.loader),
                    row.pin.as_deref().unwrap_or(""),
                    self.source_cache_scope(platform),
                );
                let store = &context.store;
                let cached = store.get::<Vec<RemoteVersion>>(&key, None);
                let ttl = if cached.as_ref().is_some_and(|v| v.is_empty()) {
                    900
                } else {
                    86400
                };
                let versions = if let Some(cached) = (!refresh)
                    .then(|| store.get::<Vec<RemoteVersion>>(&key, Some(ttl)))
                    .flatten()
                {
                    cached
                } else {
                    let result = if let Some(pin) = &row.pin {
                        provider.version(pin, &job.cancel).map(|v| vec![v])
                    } else {
                        provider.versions(
                            &project.project_id,
                            mc,
                            loader_name(env.loader),
                            &job.cancel,
                        )
                    };
                    match result {
                        Ok(list) => {
                            store.put(&key, &list)?;
                            list
                        }
                        Err(error)
                            if error.code == "notFound"
                                && matches!(row.source_policy, SourcePolicy::Auto) =>
                        {
                            store.put(&key, &Vec::<RemoteVersion>::new())?;
                            Vec::new()
                        }
                        Err(error) => {
                            if let Some(old) = cached.filter(|v| !v.is_empty()) {
                                query_warning = Some(format!(
                                    ui_text!("errors.queryFailedUsingCache"),
                                    error = error
                                ));
                                old
                            } else {
                                return Err(message(error));
                            }
                        }
                    }
                };
                let mut checksum_missing = false;
                for version in versions {
                    if version.platform != platform
                        || version.project_id != project.project_id
                        || !version.game_versions.iter().any(|v| v == mc)
                        || !version.loaders.iter().any(|v| v == loader_name(env.loader))
                        || row
                            .pin
                            .as_ref()
                            .is_some_and(|pin| *pin != version.version_id)
                    {
                        continue;
                    }
                    let eligible: Vec<_> = version
                        .files
                        .iter()
                        .filter(|f| {
                            f.digest().valid()
                                && f.size > 0
                                && f.size <= binary_files::MAX_JAR_BYTES
                        })
                        .collect();
                    if eligible.is_empty() && !version.files.is_empty() {
                        checksum_missing = true;
                    }
                    let primary = eligible.iter().find(|f| f.primary).copied().or_else(|| {
                        if eligible.len() == 1 {
                            Some(eligible[0])
                        } else {
                            None
                        }
                    });
                    let Some(file) = primary else { continue };
                    candidates.push(Candidate {
                        public: OnlineCandidate {
                            platform: Some(platform),
                            id: format!(
                                "remote:{}:{}:{}:{}",
                                platform.key(),
                                version.project_id,
                                version.version_id,
                                file.digest().value
                            ),
                            name: file.filename.clone(),
                            version: version.version.clone(),
                            channel: version.channel.clone(),
                            origin: "remote".into(),
                            comparable: version_key_for_sort(&version.version).is_some(),
                            bytes: file.size,
                        },
                        source: None,
                        remote: Some((version.clone(), file.clone())),
                        support: Some(true),
                    });
                }
                sort_candidates(&mut candidates);
                if !candidates.is_empty() {
                    break;
                }
                if platform == ModPlatform::Curseforge && checksum_missing {
                    return Err(CommandError::new(
                        "checksumUnavailable",
                        ui_text!("errors.noValidCurseForgeSHA1OrSize"),
                    ));
                }
                if query_warning.is_some() {
                    return Err(CommandError::new(
                        "network",
                        ui_text!("errors.queryFailedAndNoCachedCandidatesAvailable"),
                    ));
                }
            }
        }
        row.options.retain(|_, c| c.public.origin == "original");
        row.public.selected = candidates.first().map(|c| c.public.id.clone());
        row.public.message = if !candidates.is_empty() {
            if candidates.iter().all(|c| !c.public.comparable) {
                ui_text!("backend.selectedByFixedIDCannotCompareVersion")
            } else if candidates[0].public.origin == "library" {
                ui_text!("backend.reusingCompatibleLibraryFile")
            } else {
                ui_text!("backend.compatiblePlatformVersionSelectedExpandToChange")
            }
        } else if !identified {
            ui_text!("backend.unknownProjectSearchAndConfirmViaFetch")
        } else {
            ui_text!("backend.noTargetFileAvailableRetryOrKeep")
        }
        .into();
        if let Some(warning) = query_warning {
            row.public.message.push_str(&format!("；{warning}"));
        }
        for candidate in &candidates {
            row.options
                .insert(candidate.public.id.clone(), candidate.clone());
        }
        row.public.candidates = candidates.into_iter().map(|c| c.public).collect();
        if let Some(original) = row.options.values().find(|c| c.public.origin == "original") {
            row.public.candidates.push(original.public.clone());
        }
        update_status(row);
        Ok(())
    }
}
