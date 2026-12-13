//! 用户显式确认的版本目录发现；只读版本 JSON，不持续监听或扫描模组。
use super::*;
use std::io::Read;

pub(super) fn directory_key(path: &Path) -> String {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let value = display(&path);
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value
    }
}

pub(super) fn regroup(state: &mut LibraryCatalog) {
    for root in &mut state.game_roots {
        let versions = directory_key(&Path::new(&root.directory).join("versions"));
        root.instance_ids = state
            .instances
            .iter()
            .filter(|instance| {
                let path = fs::canonicalize(&instance.directory)
                    .unwrap_or_else(|_| PathBuf::from(&instance.directory));
                path.parent()
                    .is_some_and(|parent| directory_key(parent) == versions)
            })
            .map(|i| i.id.clone())
            .collect();
    }
}

struct Candidate {
    game: GameDirectory,
    name: String,
    value: serde_json::Value,
    environment: InstanceEnvironment,
}

impl LibraryService {
    pub(super) fn plan_game_root(&self, plan: &mut Plan, id: &str) -> Result<()> {
        let root = plan
            .next
            .game_roots
            .iter()
            .find(|r| r.id == id)
            .ok_or_else(|| rule(ui_text!("errors.gameFolderNotFound")))?
            .clone();
        let game_root = GameDirectory::open(Path::new(&root.directory))?;
        let versions = game_root.path().join("versions");
        let version_guard = platform::directory_guard(&versions)
            .map_err(|_| rule(ui_text!("errors.noAccessibleVersionsFolderHere")))?;
        capture_root(plan, game_root.path())?;
        capture_root(plan, &versions)?;
        let mut entries = fs::read_dir(&versions)?
            .take(5001)
            .collect::<std::io::Result<Vec<_>>>()?;
        if entries.len() > 5000 {
            return Err(rule(ui_text!("errors.moreThan5000EntriesInVersions")));
        }
        entries.sort_by_key(|entry| entry.file_name());
        let mut candidates = Vec::new();
        let mut skipped = 0;
        for entry in entries {
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
                skipped += 1;
                continue;
            };
            // GameDirectory 的相对解析拒绝符号链接及 Windows 重解析点。
            let relative = Path::new("versions")
                .join(&name)
                .join(format!("{name}.json"));
            let Ok(resolved) = game_root.resolve(&relative) else {
                skipped += 1;
                continue;
            };
            let value = (|| -> Result<serde_json::Value> {
                let file = scan::open_read(&resolved.path)?;
                if file.metadata()?.len() > 2 * 1024 * 1024 {
                    return Err(rule(ui_text!("errors.versionJSONTooLarge")));
                }
                let before = binary_files::hash_file(&resolved.path)?.0;
                let mut bytes = Vec::new();
                file.take(2 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
                let value: serde_json::Value = serde_json::from_slice(&bytes)?;
                if !value.is_object()
                    || !value.get("id").is_some_and(serde_json::Value::is_string)
                    || !(value
                        .get("mainClass")
                        .is_some_and(serde_json::Value::is_string)
                        || value
                            .get("inheritsFrom")
                            .is_some_and(serde_json::Value::is_string))
                {
                    return Err(rule(ui_text!("errors.missingVersionJSONId")));
                }
                if binary_files::hash_file(&resolved.path)?.0 != before {
                    return Err(rule(ui_text!("errors.versionJSONChangedDuringScan")));
                }
                plan.checks.insert(resolved.path.clone(), Some(before));
                Ok(value)
            })();
            let Ok(value) = value else {
                skipped += 1;
                continue;
            };
            let game = GameDirectory::open(&entry.path())?;
            capture_root(plan, game.path())?;
            let environment = scan::environment_from_version(&value);
            candidates.push(Candidate {
                game,
                name,
                value,
                environment,
            });
        }
        drop(version_guard);
        // 继承只在本次已验证的版本声明中有界解析，禁止按任意父路径查找。
        for _ in 0..8 {
            let environments: HashMap<_, _> = candidates
                .iter()
                .map(|c| (c.name.clone(), c.environment.clone()))
                .collect();
            let mut changed = false;
            for candidate in &mut candidates {
                if let Some(parent) = candidate
                    .value
                    .get("inheritsFrom")
                    .and_then(serde_json::Value::as_str)
                    .and_then(|p| environments.get(p))
                {
                    if candidate.environment.minecraft_version.is_none()
                        && parent.minecraft_version.is_some()
                    {
                        candidate.environment.minecraft_version = parent.minecraft_version.clone();
                        changed = true;
                    }
                    if candidate.environment.loader == LoaderKind::Unknown
                        && parent.loader != LoaderKind::Unknown
                        && (parent.loader != LoaderKind::Vanilla
                            || candidate
                                .value
                                .get("mainClass")
                                .and_then(serde_json::Value::as_str)
                                .is_none_or(|main| main.starts_with("net.minecraft.")))
                        && !candidate
                            .environment
                            .evidence
                            .iter()
                            .any(|e| e == "ENVIRONMENT_AMBIGUOUS")
                    {
                        candidate.environment.loader = parent.loader;
                        candidate.environment.loader_version = parent.loader_version.clone();
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut known: HashMap<_, _> = plan
            .next
            .instances
            .iter()
            .enumerate()
            .map(|(index, i)| (directory_key(Path::new(&i.directory)), index))
            .collect();
        let mut added = 0;
        let mut reused = 0;
        for candidate in candidates {
            if !candidate.environment.loader.supports_mods() {
                plan.preview.excluded.push(format!(
                    "{}：{}",
                    candidate.name,
                    if candidate.environment.loader == LoaderKind::Vanilla {
                        ui_text!("errors.vanillaMinecraftDoesNotLoadModsDirectly")
                    } else {
                        ui_text!("errors.unknownOrUnsupportedLoader")
                    }
                ));
                continue;
            }
            let key = directory_key(candidate.game.path());
            if let Some(&index) = known.get(&key) {
                if !plan.next.instances[index].environment.manual
                    && root.instance_ids.contains(&plan.next.instances[index].id)
                {
                    if serde_json::to_value(&plan.next.instances[index].environment)?
                        != serde_json::to_value(&candidate.environment)?
                    {
                        plan.preview.changes.push(format!(
                            ui_text!("backend.updateDetectedEnvironment"),
                            name = plan.next.instances[index].name
                        ));
                    }
                    plan.next.instances[index].environment = candidate.environment;
                }
                reused += 1;
                continue;
            }
            let mods = if root.isolated {
                candidate.game.path().join("mods")
            } else {
                game_root.path().join("mods")
            };
            let mods = resolve_directory(&mods)?;
            let instance = ManagedInstance {
                id: uid(),
                name: candidate.name,
                directory: display(candidate.game.path()),
                mods_directory: display(&mods),
                environment: candidate.environment,
            };
            plan.preview.changes.push(format!(
                ui_text!("backend.registerInstanceMods"),
                name = instance.name,
                path = instance.mods_directory
            ));
            known.insert(key, plan.next.instances.len());
            plan.next.instances.push(instance);
            added += 1;
        }
        regroup(&mut plan.next);
        self.check_overlap(&plan.next)?;
        plan.preview.changes.push(format!(
            ui_text!("backend.scanGameFolderNewExistingInstances"),
            path = root.directory,
            added = added,
            reused = reused
        ));
        if reused > 0 {
            plan.preview.notices.push(
                ui_text!("backend.existingInstancesKeepNamesManualEnvironmentSettings").into(),
            );
        }
        if skipped > 0 {
            plan.preview.notices.push(format!(
                ui_text!("backend.skippedFoldersWithoutAValidMatchingVersion"),
                skipped = skipped
            ));
        }
        plan.preview
            .notices
            .push(ui_text!("backend.registrationOnlyNoModsFolderCreationImports").into());
        Ok(())
    }
}
