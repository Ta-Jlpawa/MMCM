//! 追加协调者只交付受控来源与预期身份，不接触内部计划结构。
use super::*;
#[derive(Clone)]
pub(crate) struct AppendSource {
    pub file: LibraryFile,
    pub path: PathBuf,
    pub enabled: bool,
}
pub(crate) struct AppendPreparation {
    pub target_id: String,
    pub base_revision: u32,
    pub target_stamp: String,
    pub target_identity: String,
    pub originals: Vec<AppendSource>,
    pub desired: Vec<AppendSource>,
    pub dependency_only: BTreeSet<String>,
    pub warnings: Vec<String>,
    pub blockers: Vec<String>,
    pub compatibility: Vec<String>,
    pub skipped: Vec<String>,
    pub record_kind: String,
}
impl LibraryService {
    pub(crate) fn prepare_append(
        &self,
        request: AppendPreparation,
    ) -> Result<(LibraryPreview, bool)> {
        let _lease = self.store.write()?;
        let state = self.load()?;
        let target = find_instance(&state, &request.target_id)?.clone();
        if state.revision != request.base_revision
            || inventory_stamp(&target)? != request.target_stamp
            || crate::application::instance_reader::target_identity(&target)?
                != request.target_identity
        {
            return Err(CommandError::new(
                "stalePlan",
                "准备期间记录或目标目录发生变化，请重新选择",
            )
            .into());
        }
        let original = serde_json::to_string(&state)?;
        let mut plan = self.new_plan(state);
        for source in &request.originals {
            plan.checks
                .insert(source.path.clone(), Some(source.file.sha256.clone()));
            capture_root(
                &mut plan,
                source.path.parent().ok_or_else(|| rule("来源目录无效"))?,
            )?;
        }
        let mut sources = Vec::new();
        for source in request.desired {
            if hash_if_exists(&source.path)?.as_deref() != Some(&source.file.sha256) {
                return Err(CommandError::new("sourceChanged", "准备后的来源文件已变化").into());
            }
            plan.checks
                .insert(source.path.clone(), Some(source.file.sha256.clone()));
            capture_root(
                &mut plan,
                source.path.parent().ok_or_else(|| rule("来源路径无效"))?,
            )?;
            sources.push((source.file, source.enabled, source.path));
        }
        plan.dependency_only = request.dependency_only;
        self.apply_sources(&mut plan, &target.id, sources, "append")?;
        let replaces = plan.changes.iter().any(|c| c.before.is_some());
        if replaces {
            plan.preview
                .notices
                .push("目标现有文件或启用状态将改变，请核对最终操作预览".into());
        }
        plan.preview.compatibility.extend(request.compatibility);
        plan.preview.notices.extend(request.warnings);
        plan.preview.blockers.extend(request.blockers);
        plan.preview.excluded = request
            .skipped
            .into_iter()
            .map(|n| format!("跳过：{n}"))
            .collect();
        if !plan.changes.is_empty() {
            plan.next.recent_appends.insert(
                target.id,
                AppendRecord {
                    migration: None,
                    id: plan.preview.id.clone(),
                    completed_at: crate::application::online_store::now(),
                    notes: plan.preview.compatibility.clone(),
                    kind: request.record_kind,
                    changes: plan
                        .changes
                        .iter()
                        .map(|c| AppendChange {
                            path: display(&c.path),
                            before: c.before.clone(),
                            after: c.after.clone(),
                        })
                        .collect(),
                },
            );
        }
        Ok((self.finish_preview(plan, original)?, replaces))
    }
}
