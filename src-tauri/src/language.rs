use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

type Dictionary = BTreeMap<String, Value>;
const DEFAULT: &str = "zh-CN";
const SYSTEM: &str = "system";
const MAX_SIZE: u64 = 2 * 1024 * 1024;

struct Catalog {
    root: PathBuf,
    names: BTreeMap<String, String>,
    packs: BTreeMap<String, Dictionary>,
    warnings: Vec<String>,
    system: String,
    choice: Mutex<String>,
}

fn valid_tag(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && tag.len() <= 35
        && parts.all(|p| (2..=8).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn read_json(path: &Path) -> Option<Value> {
    use std::io::Read;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_SIZE {
        return None;
    }
    let mut text = String::new();
    fs::File::open(path)
        .ok()?
        .take(MAX_SIZE + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_SIZE {
        return None;
    }
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

fn fields(text: &str) -> Option<BTreeSet<&str>> {
    if text.trim().is_empty() || text.contains('\0') || text.contains('<') && text.contains('>') {
        return None;
    }
    let mut fields = BTreeSet::new();
    let mut segments = text.split('{');
    if segments.next()?.contains('}') {
        return None;
    }
    for segment in segments {
        let (key, rest) = segment.split_once('}')?;
        if key.is_empty() || rest.contains('}') {
            return None;
        }
        fields.insert(key);
    }
    Some(fields)
}

fn valid_entry(reference: &Value, value: &Value) -> bool {
    let Some(expected) = reference.as_str().and_then(fields) else {
        return false;
    };
    let valid = |v: &Value| {
        v.as_str()
            .is_some_and(|s| fields(s).as_ref() == Some(&expected))
    };
    if let Some(forms) = value.as_object() {
        return expected.contains("count")
            && forms.contains_key("other")
            && forms.iter().all(|(k, v)| {
                matches!(
                    k.as_str(),
                    "zero" | "one" | "two" | "few" | "many" | "other"
                ) && valid(v)
            });
    }
    valid(value)
}

fn flatten(doc: &Value) -> Dictionary {
    let mut result = Dictionary::new();
    for (module, body) in doc.as_object().into_iter().flatten() {
        if module == "_meta" {
            continue;
        }
        for (key, value) in body.as_object().into_iter().flatten() {
            result.insert(format!("{module}.{key}"), value.clone());
        }
    }
    result
}

fn system_locale() -> String {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
        let mut text = [0u16; 85];
        // 使用 Windows 界面语言，不受区域数字格式设置影响。
        let n = unsafe {
            LCIDToLocaleName(
                GetUserDefaultUILanguage().into(),
                text.as_mut_ptr(),
                text.len() as i32,
                0,
            )
        };
        if n > 1 {
            return String::from_utf16_lossy(&text[..n as usize - 1]);
        }
    }
    DEFAULT.into()
}

impl Catalog {
    fn load(root: PathBuf, system: &str) -> Self {
        let mut names = BTreeMap::new();
        let mut packs = BTreeMap::new();
        for data in [
            include_str!("../../src/lib/i18n/locales/zh-CN.json"),
            include_str!("../../src/lib/i18n/locales/en-US.json"),
        ] {
            let doc: Value = serde_json::from_str(data).expect("validated built-in locale");
            let id = doc["_meta"]["locale"].as_str().unwrap().to_owned();
            names.insert(
                id.clone(),
                doc["_meta"]["name"].as_str().unwrap().to_owned(),
            );
            packs.insert(id, flatten(&doc));
        }
        let base = packs[DEFAULT].clone();
        let mut warnings = vec![];
        for entry in fs::read_dir(root.join("languages"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".json").unwrap();
            let Some(doc) = read_json(&path) else {
                warnings.push(name);
                continue;
            };
            let meta = &doc["_meta"];
            let display = meta["name"].as_str().unwrap_or("").trim();
            if !valid_tag(id)
                || meta["locale"] != id
                || meta["version"] != 1
                || display.len() > 100
                || fields(display).is_none()
                || doc
                    .as_object()
                    .is_none_or(|o| o.values().any(|v| !v.is_object()))
            {
                warnings.push(name);
                continue;
            }
            let mut overrides = flatten(&doc);
            let count = overrides.len();
            overrides.retain(|k, v| base.get(k).is_some_and(|r| valid_entry(r, v)));
            if count != overrides.len() {
                warnings.push(name.clone());
            }
            names.insert(id.into(), display.into());
            packs.entry(id.into()).or_default().extend(overrides);
        }
        let primary = system.split('-').next().unwrap_or_default();
        let system = names
            .keys()
            .find(|k| k.eq_ignore_ascii_case(system))
            .or_else(|| {
                names.keys().find(|k| {
                    k.split('-')
                        .next()
                        .unwrap_or_default()
                        .eq_ignore_ascii_case(primary)
                })
            })
            .cloned()
            .unwrap_or_else(|| DEFAULT.into());
        let path = root.join("data/language.json");
        let mut choice = SYSTEM.to_owned();
        if path.exists() {
            let pref = read_json(&path);
            let id = pref
                .as_ref()
                .and_then(|p| p["language"].as_str())
                .unwrap_or_default();
            choice = if id == SYSTEM || names.contains_key(id) {
                id.into()
            } else {
                warnings.push("data/language.json".into());
                DEFAULT.into()
            };
        }
        Self {
            root,
            names,
            packs,
            warnings,
            system,
            choice: Mutex::new(choice),
        }
    }
    fn save(&self, language: &str) -> io::Result<()> {
        let mut choice = self.choice.lock().unwrap();
        if language != SYSTEM && !self.names.contains_key(language) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        *choice = language.into();
        let dir = self.root.join("data");
        fs::create_dir_all(&dir)?;
        let tmp = dir.join(format!(".language-{}.tmp", std::process::id()));
        let mut file = fs::File::create_new(&tmp)?;
        let saved = (|| {
            file.write_all(json!({"language":language}).to_string().as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, dir.join("language.json"))
        })();
        if saved.is_err() {
            let _ = fs::remove_file(tmp);
        }
        saved
    }
}

fn catalog() -> &'static Catalog {
    static LANG: OnceLock<Catalog> = OnceLock::new();
    LANG.get_or_init(|| {
        Catalog::load(
            std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_owned))
                .unwrap_or_default(),
            &system_locale(),
        )
    })
}

#[tauri::command]
pub fn language_catalog(
    window: tauri::WebviewWindow,
) -> Result<Value, mmcm_core::domain::CommandError> {
    crate::library::authorize(&window)?;
    let c = catalog();
    Ok(
        json!({"names":c.names,"system":c.system,"choice":*c.choice.lock().unwrap(),"warnings":c.warnings}),
    )
}

#[tauri::command]
pub fn language_resource(
    window: tauri::WebviewWindow,
    language: String,
) -> Result<Dictionary, String> {
    crate::library::authorize(&window).map_err(|e| e.code)?;
    catalog()
        .packs
        .get(&language)
        .cloned()
        .ok_or_else(|| "unknownLocale".into())
}

#[tauri::command]
pub fn language_save(window: tauri::WebviewWindow, language: String) -> Result<(), String> {
    crate::library::authorize(&window).map_err(|e| e.code)?;
    catalog().save(&language).map_err(|e| e.to_string())
}

pub fn text(key: &str) -> String {
    let c = catalog();
    let selected = c.choice.lock().unwrap();
    let id = if *selected == SYSTEM {
        &c.system
    } else {
        &*selected
    };
    c.packs
        .get(id)
        .and_then(|m| m.get(key))
        .or_else(|| c.packs[DEFAULT].get(key))
        .and_then(Value::as_str)
        .unwrap_or(key)
        .to_owned()
}

pub fn diagnostic(raw: &str) -> String {
    let Some(msg) = mmcm_core::domain::UiMessage::describe(raw) else {
        return raw.to_owned();
    };
    let mut line = text(&msg.key);
    for (name, value) in msg.args {
        let value = if name == "error" && value.len() < raw.len() {
            diagnostic(&value)
        } else {
            value
        };
        line = line.replace(&format!("{{{name}}}"), &value);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_and_partial_catalogs() {
        let root = std::env::temp_dir().join(format!(
            "mmcm-i18n-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let dir = root.join("languages");
        fs::create_dir(&dir).unwrap();
        let initial = Catalog::load(root.clone(), "en-GB");
        assert_eq!(initial.system, "en-US");
        assert_eq!(*initial.choice.lock().unwrap(), "system");
        assert_eq!(Catalog::load(root.clone(), "es-MX").system, DEFAULT);
        fs::write(dir.join("ja-JP.json"),r#"{"_meta":{"locale":"ja-JP","name":"日本語","version":1},"common":{"confirm":"確認","cancel":"<em>no</em>"}}"#).unwrap();
        fs::write(dir.join("en-US.json"),r#"{"_meta":{"locale":"en-US","name":"English","version":1},"common":{"refresh":"Reload"},"selection":{"selectedCount":"{bad}"}}"#).unwrap();
        fs::write(dir.join("broken.json"), "{").unwrap();
        let with = Catalog::load(root.clone(), "ja-JP");
        assert_eq!(with.system, "ja-JP");
        assert!(with.warnings.len() >= 3);
        assert!(!with.packs["ja-JP"].contains_key("common.cancel"));
        assert_eq!(with.packs["ja-JP"]["common.confirm"], "確認");
        assert_eq!(with.packs["en-US"]["common.refresh"], "Reload");
        assert_eq!(
            with.packs["en-US"]["selection.selectedCount"]["one"],
            "{count} file selected"
        );
        assert!(with.save("../bad").is_err());
        with.save("en-US").unwrap();
        with.save("ja-JP").unwrap();
        assert_eq!(
            *Catalog::load(root.clone(), "zh-CN").choice.lock().unwrap(),
            "ja-JP"
        );
        fs::remove_file(dir.join("ja-JP.json")).unwrap();
        assert_eq!(
            *Catalog::load(root.clone(), "en-US").choice.lock().unwrap(),
            DEFAULT
        );
        fs::remove_dir_all(&root).unwrap();
    }
}
