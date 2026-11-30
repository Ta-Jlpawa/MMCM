//! 模组计划的生命周期与文件提交；计划容器不向业务协调者暴露。
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Change {
    pub(super) path: PathBuf,
    pub(super) source: Option<PathBuf>,
    pub(super) before: Option<String>,
    pub(super) after: Option<String>,
}
pub(super) struct Plan {
    pub(super) imports: Option<ImportContext>,
    pub(super) scope: ChangeScope,
    pub(super) preview: LibraryPreview,
    pub(super) next: LibraryCatalog,
    pub(super) base_revision: u32,
    pub(super) changes: Vec<Change>,
    pub(super) instance_deletion: Option<super::deletion::InstanceDeletion>,
    pub(super) checks: BTreeMap<PathBuf, Option<String>>,
    pub(super) roots: BTreeMap<PathBuf, String>,
    pub(super) directories: Vec<PathBuf>,
    pub(super) inventories: Vec<(ManagedInstance, String)>,
    pub(super) created: Instant,
    pub(super) online_revision: String,
    pub(super) dependency_only: BTreeSet<String>,
}

pub(super) fn change_scope(before: &LibraryCatalog, plan: &Plan) -> Result<ChangeScope> {
    let file_map = before
        .files
        .iter()
        .map(|f| Ok((f.id.as_str(), serde_json::to_string(f)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut file_ids = BTreeSet::new();
    for f in &plan.next.files {
        if file_map.get(f.id.as_str()) != Some(&serde_json::to_string(f)?)
            || f.mods
                .iter()
                .any(|m| before.tags.get(&m.id) != plan.next.tags.get(&m.id))
        {
            file_ids.insert(f.id.clone());
        }
    }
    let new_ids = plan
        .next
        .files
        .iter()
        .map(|f| f.id.as_str())
        .collect::<BTreeSet<_>>();
    file_ids.extend(
        before
            .files
            .iter()
            .filter(|f| !new_ids.contains(f.id.as_str()))
            .map(|f| f.id.clone()),
    );
    let normalize = |p: &Path| display(p).replace('/', "\\").to_lowercase();
    let changed_paths = plan
        .changes
        .iter()
        .map(|c| normalize(&c.path))
        .collect::<Vec<_>>();
    let mut instance_ids = BTreeSet::new();
    let mut instance_files_changed = false;
    let old_instances = before
        .instances
        .iter()
        .map(|i| (i.id.as_str(), i))
        .collect::<BTreeMap<_, _>>();
    for i in before.instances.iter().chain(&plan.next.instances) {
        let changed = [
            PathBuf::from(&i.mods_directory),
            Path::new(&i.directory).join(".mmcm-disabled"),
        ]
        .iter()
        .any(|p| {
            let prefix = format!("{}\\", normalize(p).trim_end_matches('\\'));
            changed_paths.iter().any(|c| c.starts_with(&prefix))
        });
        if changed {
            instance_files_changed = true;
            instance_ids.insert(i.id.clone());
        }
    }
    for i in &plan.next.instances {
        if old_instances
            .get(i.id.as_str())
            .map(serde_json::to_string)
            .transpose()?
            != Some(serde_json::to_string(i)?)
        {
            instance_ids.insert(i.id.clone());
            instance_files_changed = true;
        }
    }
    instance_ids.extend(
        before
            .instances
            .iter()
            .filter(|i| !plan.next.instances.iter().any(|n| n.id == i.id))
            .map(|i| i.id.clone()),
    );
    let old_groups: BTreeMap<_, _> = before
        .groups
        .iter()
        .map(|g| Ok((g.id.clone(), serde_json::to_string(g)?)))
        .collect::<Result<_>>()?;
    let new_groups: BTreeMap<_, _> = plan
        .next
        .groups
        .iter()
        .map(|g| Ok((g.id.clone(), serde_json::to_string(g)?)))
        .collect::<Result<_>>()?;
    let group_ids = old_groups
        .keys()
        .chain(new_groups.keys())
        .filter(|id| old_groups.get(*id) != new_groups.get(*id))
        .cloned()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let information_hashes = before
        .files
        .iter()
        .chain(&plan.next.files)
        .filter(|f| file_ids.contains(&f.id))
        .map(|f| f.sha256.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    Ok(ChangeScope {
        group_ids,
        information_hashes,
        locations_changed: before.library_root != plan.next.library_root,
        directories_changed: serde_json::to_string(&before.game_roots)?
            != serde_json::to_string(&plan.next.game_roots)?
            || serde_json::to_string(&before.instances)?
                != serde_json::to_string(&plan.next.instances)?,
        revision: Some(plan.next.revision),
        file_ids: file_ids.into_iter().collect(),
        instance_ids: instance_ids.into_iter().collect(),
        instance_files_changed,
        catalog: true,
        conservative: false,
    })
}

#[derive(Clone, Default)]
pub(super) struct ModFileExecutor {
    plans: Arc<Mutex<HashMap<String, Plan>>>,
    deleting_instances: Arc<AtomicUsize>,
}
struct ActiveInstanceDeletion<'a>(&'a AtomicUsize);
impl Drop for ActiveInstanceDeletion<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl ModFileExecutor {
    pub(super) fn deleting_instance(&self) -> bool {
        self.deleting_instances.load(Ordering::SeqCst) > 0
    }
    pub(super) fn register(&self, plan: Plan) -> Result<()> {
        let mut plans = self.plans.lock().map_err(|_| rule("计划状态锁不可用"))?;
        plans.retain(|_, p| p.created.elapsed().as_secs() < 300);
        if plans.len() >= 32 {
            plans.clear();
        }
        plans.insert(plan.preview.id.clone(), plan);
        Ok(())
    }
    pub(super) fn discard(&self, id: &str) -> Result<()> {
        self.plans
            .lock()
            .map_err(|_| rule("计划状态锁不可用"))?
            .remove(id);
        Ok(())
    }
    pub(super) fn execute(
        &self,
        library: &LibraryService,
        id: &str,
        force_compatibility: bool,
        fail_after: Option<usize>,
        cancel: Option<&AtomicBool>,
    ) -> Result<LibraryOutcome> {
        let _lease = library.store.write()?;
        let mut plan = self
            .plans
            .lock()
            .map_err(|_| rule("任务锁不可用"))?
            .remove(id)
            .ok_or_else(|| {
                LibraryError::Rejected(CommandError::new("stalePlan", "预览已失效，请重新生成"))
            })?;
        if plan.created.elapsed().as_secs() > 300
            || library.load()?.revision != plan.base_revision
            || OnlineStore::open(&library.paths)
                .map(|s| s.revision())
                .unwrap_or_default()
                != plan.online_revision
        {
            return Err(LibraryError::Rejected(CommandError::new(
                "stalePlan",
                "记录已变化，请重新预览",
            )));
        }
        if !plan.preview.blockers.is_empty() {
            return Err(rule("必须先处理文件冲突、重复 ID 或失效引用"));
        }
        if plan.preview.no_change {
            return Ok(LibraryOutcome {
                scope: ChangeScope::default(),
                success: true,
                message: "已一致".into(),
                residual_directory: None,
            });
        }
        if !plan.preview.compatibility.is_empty() && !force_compatibility {
            return Err(rule("兼容性问题尚未明确确认"));
        }
        if let Some(deletion) = plan.instance_deletion.take() {
            self.deleting_instances.fetch_add(1, Ordering::SeqCst);
            let _active = ActiveInstanceDeletion(&self.deleting_instances);
            return super::deletion::execute(deletion, plan, _lease, fail_after);
        }
        let mut guards = Vec::new();
        let mut locks = Vec::new();
        let mut identities = BTreeSet::new();
        for (root, identity) in &plan.roots {
            let guard = platform::directory_guard(root)?;
            if platform::identity(&guard)? != *identity {
                return Err(rule("目录已经变化，请重新预览"));
            }
            guards.push(guard);
            identities.insert(identity.clone());
        }
        for identity in identities {
            locks.push(platform::DirectoryMutex::acquire("Instance", &identity)?);
        }
        // 同一阶段每个相关文件只计算一次哈希，保留源与目标的独立核验。
        let mut observed = HashMap::<PathBuf, Option<String>>::new();
        let mut current_hash = |path: &Path| -> Result<Option<String>> {
            if let Some(hash) = observed.get(path) {
                return Ok(hash.clone());
            }
            let hash = hash_if_exists(path)?;
            observed.insert(path.to_owned(), hash.clone());
            Ok(hash)
        };
        for (path, expected) in &plan.checks {
            if current_hash(path)? != *expected {
                return Err(LibraryError::Rejected(CommandError::new(
                    "sourceChanged",
                    "预览后文件已变化，请重新预览",
                )));
            }
        }
        for (instance, expected) in &plan.inventories {
            if inventory_stamp(instance)? != *expected {
                return Err(LibraryError::Rejected(CommandError::new(
                    "sourceChanged",
                    "实例清单已改变，请重新预览",
                )));
            }
        }
        for c in &plan.changes {
            if current_hash(&c.path)? != c.before {
                return Err(rule("预览后目标已变化"));
            }
            if let Some(source) = &c.source
                && current_hash(source)? != c.after
            {
                return Err(rule("来源文件已变化"));
            }
            if c.before.is_some() && fs::metadata(&c.path)?.permissions().readonly() {
                return Err(rule("目标文件为只读，未执行修改"));
            }
        }
        // 同时保留本次原件和候选的预算；失败回退材料不占用永久快照目录。
        let mut staging_bytes = 0u64;
        let mut target_bytes = BTreeMap::<PathBuf, u64>::new();
        for c in &plan.changes {
            if c.before.is_some() {
                staging_bytes += fs::metadata(&c.path)?.len();
            }
            if let Some(source) = &c.source {
                let bytes = fs::metadata(source)?.len();
                staging_bytes += bytes;
                let mut parent = c
                    .path
                    .parent()
                    .ok_or_else(|| rule("目标路径无效"))?
                    .to_owned();
                while !parent.exists() {
                    parent = parent
                        .parent()
                        .ok_or_else(|| rule("目标父目录不存在"))?
                        .to_owned();
                }
                *target_bytes.entry(parent).or_default() += bytes;
            }
        }
        if platform::available_space(library.paths.data_root())? < staging_bytes + 1024 * 1024 {
            return Err(rule("程序数据目录空间不足，未执行修改"));
        }
        for (directory, bytes) in target_bytes {
            if platform::available_space(&directory)? < bytes + 1024 * 1024 {
                return Err(rule("目标目录空间不足，未执行修改"));
            }
        }
        let temporary = library
            .paths
            .data_root()
            .join("staging")
            .join(format!("v1-{id}"));
        fs::create_dir(&temporary)?;
        let temporary_guard = platform::directory_guard(&temporary)?;
        let mut attempted = Vec::new();
        let mut created_directories = Vec::new();
        let mut new_guards = Vec::new();
        let run = (|| -> Result<()> {
            for directory in &plan.directories {
                fs::create_dir(directory)?;
                created_directories.push(directory.clone());
                new_guards.push(platform::directory_guard(directory)?);
            }
            // 临时材料只用于这次失败回退，准备齐全后才改动目标。
            for (n, c) in plan.changes.iter().enumerate() {
                if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                    return Err(LibraryError::Rejected(CommandError::new(
                        "cancelled",
                        "操作已取消",
                    )));
                }
                if c.before.is_some() {
                    copy_checked(
                        &c.path,
                        &temporary.join(format!("{n}.before")),
                        c.before.as_deref(),
                    )?;
                }
                if let Some(source) = &c.source {
                    copy_checked(
                        source,
                        &temporary.join(format!("{n}.after")),
                        c.after.as_deref(),
                    )?;
                }
            }
            fs::write(
                temporary.join("pending.json"),
                serde_json::to_vec(&plan.changes)?,
            )?;
            for (n, c) in plan.changes.iter().enumerate() {
                if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                    return Err(LibraryError::Rejected(CommandError::new(
                        "cancelled",
                        "操作已取消",
                    )));
                }
                if fail_after == Some(n) {
                    return Err(rule("测试注入：已提交前序文件后执行失败"));
                }
                if hash_if_exists(&c.path)? != c.before {
                    return Err(rule("执行前目标已被外部改变"));
                }
                attempted.push(n);
                install(
                    &c.path,
                    if c.after.is_some() {
                        Some(temporary.join(format!("{n}.after")))
                    } else {
                        None
                    },
                )?;
                if hash_if_exists(&c.path)? != c.after {
                    return Err(rule("写入结果校验失败"));
                }
            }
            if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
                return Err(LibraryError::Rejected(CommandError::new(
                    "cancelled",
                    "操作已取消",
                )));
            }
            for record in plan
                .next
                .recent_appends
                .values_mut()
                .filter(|r| r.id == plan.preview.id)
            {
                record.completed_at = crate::application::online_store::now();
            }
            if fail_after == Some(usize::MAX) {
                return Err(CommandError::new("database", "测试注入：目录提交失败").into());
            }
            _lease.commit(plan.base_revision, &plan.next)?;
            Ok(())
        })();
        if let Err(error) = run {
            let mut residual = Vec::new();
            for n in attempted.into_iter().rev() {
                let c = &plan.changes[n];
                let restored = (|| -> Result<()> {
                    let actual = hash_if_exists(&c.path)?;
                    if actual == c.before {
                        return Ok(());
                    }
                    if actual != c.after {
                        return Err(rule("回退前文件已被外部修改"));
                    }
                    install(
                        &c.path,
                        if c.before.is_some() {
                            Some(temporary.join(format!("{n}.before")))
                        } else {
                            None
                        },
                    )?;
                    Ok(())
                })();
                if let Err(e) = restored {
                    residual.push(format!("{}：{e}", display(&c.path)));
                }
            }
            drop(temporary_guard);
            if !residual.is_empty() {
                fs::write(
                    temporary.join("failure.txt"),
                    format!("{error}\n{}", residual.join("\n")),
                )?;
                return Ok(LibraryOutcome {
                    scope: ChangeScope {
                        conservative: true,
                        ..Default::default()
                    },
                    success: false,
                    message: format!(
                        "执行失败，部分文件未能回退：{error}\n{}",
                        residual.join("\n")
                    ),
                    residual_directory: Some(display(&temporary)),
                });
            }
            fs::remove_dir_all(&temporary)?;
            drop(new_guards);
            for directory in created_directories.iter().rev() {
                let _ = fs::remove_dir(directory);
            }
            return Ok(LibraryOutcome {
                scope: ChangeScope {
                    conservative: true,
                    ..Default::default()
                },
                success: false,
                message: format!("操作失败，本次修改已回退：{error}"),
                residual_directory: None,
            });
        }
        if let Some(mut index) = FileIndex::open(library.paths.data_root()) {
            index.forget(
                &plan
                    .changes
                    .iter()
                    .filter(|c| c.after.is_none())
                    .map(|c| c.path.clone())
                    .collect::<Vec<_>>(),
            );
        }
        drop(temporary_guard);
        if let Err(error) = fs::remove_dir_all(&temporary) {
            return Ok(LibraryOutcome {
                scope: plan.scope.clone(),
                success: true,
                message: format!("已完成；临时材料清理失败：{error}，请手动清理所示目录"),
                residual_directory: Some(display(&temporary)),
            });
        }
        Ok(LibraryOutcome {
            scope: plan.scope.clone(),
            success: true,
            message: "已完成；未保留历史恢复数据".into(),
            residual_directory: None,
        })
    }
}
