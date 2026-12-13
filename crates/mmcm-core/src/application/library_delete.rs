//! 彻底删除仅处理已经登记并经用户确认的单个实例目录。
use super::*;

pub(super) struct InstanceDeletion {
    directory: GameDirectory,
    parent: GameDirectory,
    mods: Option<GameDirectory>,
}

fn inside(path: &Path, base: &Path) -> bool {
    let mut path = path.components();
    base.components().all(|part| {
        path.next().is_some_and(|other| {
            part.as_os_str().to_string_lossy().to_lowercase()
                == other.as_os_str().to_string_lossy().to_lowercase()
        })
    })
}

fn normalized(path: &Path) -> PathBuf {
    resolve_directory(path).unwrap_or_else(|_| path.to_owned())
}

impl LibraryService {
    pub(super) fn plan_instance_deletion(
        &self,
        state: &LibraryCatalog,
        instance: &ManagedInstance,
    ) -> Result<InstanceDeletion> {
        let source = Path::new(&instance.directory);
        let registered = platform::directory_guard(source)?;
        let directory = GameDirectory::open(source)?;
        if platform::identity(&registered)? != directory.identity {
            return Err(rule(ui_text!("errors.instanceFolderChangedConfirmAgain")));
        }
        let source = directory.path();
        let parent = GameDirectory::open(
            source
                .parent()
                .ok_or_else(|| rule(ui_text!("errors.cannotDeleteADriveRoot")))?,
        )?;
        let data = self.paths.data_root();
        let protected = [normalized(&self.root(state)), normalized(data)];
        let protected_parent = ["USERPROFILE", "WINDIR", "ProgramFiles", "ProgramData"]
            .into_iter()
            .filter_map(std::env::var_os)
            .any(|path| inside(&normalized(Path::new(&path)), source));
        if protected
            .iter()
            .any(|path| inside(path, source) || inside(source, path))
            || protected_parent
            || source.join("versions").is_dir()
        {
            return Err(rule(ui_text!(
                "errors.folderContainsSharedGameFilesApplicationData"
            )));
        }
        for root in &state.game_roots {
            let path = normalized(Path::new(&root.directory));
            if inside(&path, source)
                || (inside(source, &path) && !inside(parent.path(), &path.join("versions")))
            {
                return Err(rule(ui_text!(
                    "errors.sharedGameRootInvolvedStopManagingInstead"
                )));
            }
        }
        for other in state
            .instances
            .iter()
            .filter(|other| other.id != instance.id)
        {
            for raw in [&other.directory, &other.mods_directory] {
                let path = normalized(Path::new(raw));
                if inside(&path, source) || inside(source, &path) {
                    return Err(rule(ui_text!(
                        "errors.overlapsOtherInstancesStopManagingInstead"
                    )));
                }
            }
        }
        let mods = Path::new(&instance.mods_directory);
        let mods = if mods.try_exists()? {
            Some(GameDirectory::open(mods)?).filter(|mods| inside(mods.path(), source))
        } else {
            None
        };
        Ok(InstanceDeletion {
            directory,
            parent,
            mods,
        })
    }
}

fn guard(directory: &GameDirectory) -> Result<fs::File> {
    let handle = platform::directory_guard(directory.path())?;
    if platform::identity(&handle)? != directory.identity {
        return Err(rule(ui_text!(
            "errors.folderChangedAfterConfirmationConfirmAgain"
        )));
    }
    Ok(handle)
}

pub(super) fn execute(
    deletion: InstanceDeletion,
    plan: Plan,
    write: CatalogWrite<'_>,
    fail_after: Option<usize>,
) -> Result<LibraryOutcome> {
    let _parent = guard(&deletion.parent)?;
    let directory_guard = guard(&deletion.directory)?;
    let mods_guard = deletion.mods.as_ref().map(guard).transpose()?;
    let mut identities = BTreeSet::from([deletion.directory.identity.clone()]);
    identities.extend(deletion.mods.iter().map(|mods| mods.identity.clone()));
    let _locks = identities
        .iter()
        .map(|id| platform::DirectoryMutex::acquire("Instance", id))
        .collect::<std::io::Result<Vec<_>>>()?;
    let source = deletion.directory.path();
    let staging = deletion
        .parent
        .path()
        .join(format!(".mmcm-instance-delete-{}", plan.preview.id));
    fs::create_dir(&staging)?;
    let staged = staging.join("instance");
    let staging_guard = platform::directory_guard(&staging)?;
    drop(mods_guard);
    drop(directory_guard);
    if let Err(error) = platform::rename_new(source, &staged) {
        drop(staging_guard);
        let _ = fs::remove_dir(&staging);
        return Err(error.into());
    }

    let verify = || -> Result<fs::File> {
        let handle = platform::directory_guard(&staged)?;
        if platform::identity(&handle)? != deletion.directory.identity {
            return Err(rule(ui_text!("errors.folderIdentityMismatch")));
        }
        Ok(handle)
    };
    let committed = (|| -> Result<()> {
        let _staged = verify()?;
        if fail_after == Some(usize::MAX) {
            return Err(rule("测试注入：实例移除登记失败"));
        }
        write.commit(plan.base_revision, &plan.next)?;
        Ok(())
    })();
    let outcome = |success, message, residual_directory, scope| LibraryOutcome {
        ui: None,
        success,
        message,
        residual_directory,
        scope,
    };
    if let Err(error) = committed {
        let restored = platform::rename_new(&staged, source);
        drop(staging_guard);
        let scope = ChangeScope {
            conservative: true,
            ..Default::default()
        };
        if let Err(restore_error) = restored {
            return Ok(outcome(
                false,
                format!(
                    ui_text!("errors.deletionFailedCouldNotRestoreInstanceFolder"),
                    error = error,
                    restore_error = restore_error
                ),
                Some(display(&staging)),
                scope,
            ));
        }
        let _ = fs::remove_dir(&staging);
        return Ok(outcome(
            false,
            format!(
                ui_text!("errors.deletionFailedInstanceFolderRestored"),
                error = error
            ),
            None,
            scope,
        ));
    }
    drop(write);
    // 仅删除已改名并核对身份的同卷目录。标准库删除目录时不会跟随子目录链接。
    let removal = verify().and_then(|handle| {
        drop(handle);
        Ok(fs::remove_dir_all(&staged)?)
    });
    drop(staging_guard);
    if let Err(error) = removal.and_then(|()| Ok(fs::remove_dir(&staging)?)) {
        return Ok(outcome(
            false,
            format!(
                ui_text!("errors.instanceUnregisteredButSomeFilesRemain"),
                error = error
            ),
            Some(display(&staging)),
            plan.scope,
        ));
    }
    Ok(outcome(
        true,
        ui_text!("backend.instancePermanentlyDeleted").into(),
        None,
        plan.scope,
    ))
}
