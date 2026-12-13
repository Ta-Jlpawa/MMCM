use super::{
    library::LibraryService,
    transactions::{TransactionOptions, TransactionService},
};
use crate::{
    adapters::config::{self, form},
    domain::{CommandError, ConfigFormat},
    storage::{GameDirectory, platform},
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
type Result<T> = std::result::Result<T, CommandError>;

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Request {
    Begin {
        instance: String,
        mod_id: String,
        file_hash: String,
    },
    Open {
        session: String,
        document: String,
    },
    Preview {
        session: String,
        document: String,
        text: String,
    },
    Validate {
        session: String,
        document: String,
        text: String,
    },
    Save {
        session: String,
        document: String,
        stamp: String,
        text: String,
    },
    Associate {
        session: String,
        document: String,
        linked: bool,
    },
    Close {
        session: String,
    },
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    id: String,
    path: String,
    matched: bool,
    linked: bool,
}
#[derive(Serialize)]
#[serde(untagged)]
pub enum Response {
    Listing {
        session: String,
        shared: bool,
        files: Vec<Candidate>,
    },
    Document {
        text: String,
        stamp: String,
        format: ConfigFormat,
    },
    Preview(form::Form),
    Validation(Option<String>),
    Empty,
}
struct Session {
    id: String,
    instance: String,
    mod_id: String,
    root: GameDirectory,
    prefix: String,
    documents: BTreeMap<String, PathBuf>,
}
#[derive(Clone)]
pub struct ConfigEditor {
    library: LibraryService,
    active: Arc<Mutex<Option<Session>>>,
}
impl ConfigEditor {
    pub fn new(library: LibraryService) -> Self {
        Self {
            library,
            active: Default::default(),
        }
    }
    pub fn is_open(&self) -> bool {
        self.active.try_lock().map_or(true, |s| s.is_some())
    }
    fn root(&self, id: &str) -> Result<(GameDirectory, bool)> {
        let data = self.library.instance_summary()?;
        let instance = data
            .instances
            .iter()
            .find(|i| i.id == id)
            .ok_or_else(|| CommandError::new("instance", ui_text!("errors.instanceRemoved")))?;
        let shared = data
            .game_roots
            .iter()
            .find(|r| !r.isolated && r.instance_ids.iter().any(|i| i == id));
        let path = shared.map_or(&instance.directory, |r| &r.directory);
        Ok((GameDirectory::open(Path::new(path))?, shared.is_some()))
    }
    fn db(&self) -> Result<Connection> {
        Ok(Connection::open(self.library.data_paths().database())?)
    }
    fn begin(&self, instance: String, mod_id: String, file_hash: String) -> Result<Response> {
        let (root, shared) = self.root(&instance)?;
        if !self
            .library
            .instance_files(&instance)?
            .iter()
            .any(|f| f.sha256 == file_hash && f.mods.iter().any(|m| m.id == mod_id))
        {
            return Err(CommandError::new(
                "staleMod",
                ui_text!("errors.modsChangedRefreshTheInstanceList"),
            ));
        }
        let scope = serde_json::to_vec(&(&instance, &root.identity, &mod_id))
            .map_err(CommandError::internal)?;
        let prefix = format!("config-link-{}:", config::fingerprint(&scope));
        let db = self.db()?;
        let mut query = db.prepare("SELECT value FROM app_metadata WHERE key GLOB ?1")?;
        let linked = query
            .query_map([format!("{prefix}*")], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        let mut paths = Vec::new();
        let mut remaining = 100_000;
        for dir in ["config", "defaultconfigs"] {
            if root.path().join(dir).try_exists()? {
                collect(&root, Path::new(dir), &mut paths, &mut remaining, 0)?;
            }
        }
        let mut documents = BTreeMap::new();
        let mut options = Vec::new();
        for path in paths {
            let name = path.to_string_lossy().replace('\\', "/");
            let matched = matches_mod(&path, &mod_id);
            let id = uuid::Uuid::new_v4().to_string();
            documents.insert(id.clone(), path);
            options.push(Candidate {
                id,
                matched,
                linked: !matched && linked.contains(&name),
                path: name,
            });
        }
        options.sort_by(|a, b| a.path.cmp(&b.path));
        let id = uuid::Uuid::new_v4().to_string();
        let response = Response::Listing {
            session: id.clone(),
            shared,
            files: options,
        };
        let mut active = self.active.lock().map_err(CommandError::internal)?;
        if active.is_some() {
            return Err(CommandError::new(
                "busy",
                ui_text!("errors.closeTheOpenConfigurationEditorFirst"),
            ));
        }
        *active = Some(Session {
            id,
            instance,
            mod_id,
            root,
            prefix,
            documents,
        });
        Ok(response)
    }
    pub fn handle(&self, request: Request) -> Result<Response> {
        let (session, document) = match &request {
            Request::Begin {
                instance,
                mod_id,
                file_hash,
            } => {
                return self.begin(instance.clone(), mod_id.clone(), file_hash.clone());
            }
            Request::Close { session } => (session, None),
            Request::Open { session, document }
            | Request::Validate {
                session, document, ..
            }
            | Request::Preview {
                session, document, ..
            }
            | Request::Save {
                session, document, ..
            }
            | Request::Associate {
                session, document, ..
            } => (session, Some(document)),
        };
        let mut active = self.active.lock().map_err(CommandError::internal)?;
        let state = active
            .as_ref()
            .filter(|s| &s.id == session)
            .ok_or_else(|| {
                CommandError::new("staleEditor", ui_text!("errors.configurationSessionClosed"))
            })?;
        let Some(document) = document else {
            *active = None;
            return Ok(Response::Empty);
        };
        let path = state.documents.get(document).ok_or_else(|| {
            CommandError::new(
                "invalidDocument",
                ui_text!("errors.configurationFileNotFound"),
            )
        })?;
        let format = config::format_for_path(path);
        if let Request::Validate { text, .. } = request {
            return Ok(Response::Validation(form::validate(format, &text).err()));
        }
        if let Request::Preview { text, .. } = request {
            return Ok(Response::Preview(form::inspect(format, &text)));
        }
        let (root, _) = self.root(&state.instance)?;
        if root.identity != state.root.identity {
            return Err(CommandError::new(
                "rootChanged",
                ui_text!("errors.configurationFolderChangedReopenTheEditor"),
            ));
        }
        let resolved = root.resolve(path)?;
        if let Request::Associate { linked, .. } = request {
            if matches_mod(path, &state.mod_id) {
                return Err(CommandError::new(
                    "automaticAssociation",
                    ui_text!("errors.thisAutomaticLinkCannotBeChangedManually"),
                ));
            }
            let name = path.to_string_lossy().replace('\\', "/");
            let key = format!("{}{}", state.prefix, config::fingerprint(name.as_bytes()));
            let db = self.db()?;
            if linked {
                db.execute(
                    "INSERT OR REPLACE INTO app_metadata(key,value) VALUES(?1,?2)",
                    params![key, name],
                )?;
            } else {
                db.execute("DELETE FROM app_metadata WHERE key=?1", [key])?;
            }
            return Ok(Response::Empty);
        }
        let (old, identity, stamp) = read(&resolved.path)?;
        if let Request::Save {
            text,
            stamp: expected,
            ..
        } = request
        {
            if stamp != expected {
                return Err(CommandError::new(
                    "configConflict",
                    ui_text!("errors.fileChangedOnDiskYourDraftIs"),
                ));
            }
            form::validate(format, &text).map_err(|m| CommandError::new("invalidConfig", m))?;
            let tx = TransactionService::open(self.library.data_paths())?;
            let plan = tx.prepare_document(
                &root,
                path,
                &identity,
                &config::fingerprint(old.as_bytes()),
                text,
            )?;
            tx.commit(&plan, &mut TransactionOptions::default())?;
            let (latest, _, stamp) = read(&resolved.path)?;
            if config::fingerprint(latest.as_bytes()) != plan.preview().candidate_sha256 {
                return Err(CommandError::new(
                    "configConflict",
                    ui_text!("errors.fileChangedAgainAfterSaving"),
                ));
            }
            return Ok(Response::Document {
                text: latest,
                stamp,
                format,
            });
        }
        Ok(Response::Document {
            text: old,
            stamp,
            format,
        })
    }
}

fn read(path: &Path) -> Result<(String, String, String)> {
    let mut file = super::scan::open_read(path)?;
    let id = platform::identity(&file)?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(config::MAX_CONFIG_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > config::MAX_CONFIG_BYTES || bytes.contains(&0) {
        return Err(CommandError::new(
            "unsupportedConfig",
            ui_text!("errors.onlyUTF8TextUpTo5Detail"),
        ));
    }
    let stamp = format!("{id}:{}", config::fingerprint(&bytes));
    let text = String::from_utf8(bytes).map_err(|_| {
        CommandError::new("encoding", ui_text!("errors.configurationIsNotUTF8Text"))
    })?;
    Ok((text, id, stamp))
}
fn matches_mod(path: &Path, id: &str) -> bool {
    let stem = path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let id = id.to_ascii_lowercase();
    stem == id
        || ["-common", "-client", "-server"]
            .iter()
            .any(|suffix| stem.strip_suffix(suffix) == Some(&id))
        || path
            .parent()
            .into_iter()
            .flat_map(Path::iter)
            .skip(1)
            .any(|p| p.to_str().is_some_and(|s| s.eq_ignore_ascii_case(&id)))
}
fn collect(
    root: &GameDirectory,
    relative: &Path,
    out: &mut Vec<PathBuf>,
    remaining: &mut usize,
    depth: usize,
) -> Result<()> {
    if depth > 64 {
        return Err(CommandError::new(
            "resourceLimit",
            ui_text!("errors.configurationFoldersNestedTooDeeply"),
        ));
    }
    let dir = root.path().join(relative);
    let _guard = platform::directory_guard(&dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        *remaining = remaining.checked_sub(1).ok_or_else(|| {
            CommandError::new(
                "resourceLimit",
                ui_text!("errors.tooManyConfigurationEntries"),
            )
        })?;
        let meta = fs::symlink_metadata(entry.path())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
        }
        let child = relative.join(entry.file_name());
        if meta.is_dir() {
            collect(root, &child, out, remaining, depth + 1)?;
        } else if meta.is_file()
            && child
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "toml"
                            | "json"
                            | "json5"
                            | "jsonc"
                            | "cfg"
                            | "ini"
                            | "properties"
                            | "yaml"
                            | "yml"
                            | "txt"
                    )
                })
        {
            out.push(child);
        }
    }
    Ok(())
}
