use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::LazyLock,
};
use ts_rs::TS;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
pub struct UiMessage {
    pub key: String,
    pub args: BTreeMap<String, String>,
}

struct Template {
    key: String,
    parts: Vec<(String, String)>,
    prefix: String,
}

struct Messages {
    exact: HashMap<String, String>,
    templates: Vec<Template>,
}

// 为旧的核心接口增加结构化消息，只解析消息字段，路径和用户数据不参与扫描。
static MESSAGES: LazyLock<Messages> = LazyLock::new(|| {
    let base: serde_json::Value =
        serde_json::from_str(include_str!("../../../../src/lib/i18n/locales/zh-CN.json")).unwrap();
    let mut exact = HashMap::new();
    let mut templates = Vec::new();
    for module in ["progress", "errors", "backend", "native", "startup"] {
        for (id, value) in base[module].as_object().unwrap() {
            let key = format!("{module}.{id}");
            let Some(text) = value.as_str() else { continue };
            if !text.contains('{') {
                exact.insert(text.to_owned(), key);
                continue;
            }
            let mut segments = text.split('{');
            let prefix = segments.next().unwrap().to_owned();
            let parts = segments
                .filter_map(|s| s.split_once('}').map(|(k, v)| (k.to_owned(), v.to_owned())))
                .collect();
            templates.push(Template { key, parts, prefix });
        }
    }
    templates.sort_by_key(|t| {
        std::cmp::Reverse(t.prefix.len() + t.parts.iter().map(|(_, s)| s.len()).sum::<usize>())
    });
    Messages { exact, templates }
});

impl UiMessage {
    pub fn describe(text: &str) -> Option<Self> {
        if text.is_empty() || text.is_ascii() {
            return None;
        }
        if let Some(key) = MESSAGES.exact.get(text) {
            return Some(Self {
                key: key.clone(),
                args: BTreeMap::new(),
            });
        }
        MESSAGES
            .templates
            .iter()
            .find_map(|template| template.capture(text))
    }
    pub fn list<'a>(items: impl IntoIterator<Item = &'a String>) -> BTreeMap<String, Self> {
        items
            .into_iter()
            .filter_map(|line| Self::describe(line).map(|m| (line.to_owned(), m)))
            .collect()
    }
}
impl Template {
    fn capture(&self, text: &str) -> Option<UiMessage> {
        let mut rest = text.strip_prefix(&self.prefix)?;
        let mut args = BTreeMap::new();
        for (i, (name, sep)) in self.parts.iter().enumerate() {
            let (value, tail) = if i + 1 == self.parts.len() {
                (rest.strip_suffix(sep)?, "")
            } else {
                rest.split_once(sep)?
            };
            if value.is_empty() {
                return None;
            }
            args.insert(name.clone(), value.to_owned());
            rest = tail;
        }
        Some(UiMessage {
            key: self.key.clone(),
            args,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_descriptors_keep_identifiers() {
        let path = r"config/测试文件.toml";
        let text = format!(ui_text!("backend.removePath"), path = path);
        let value = UiMessage::describe(&text).unwrap();
        assert_eq!(value.key, "backend.removePath");
        assert_eq!(value.args["path"], path);
        assert!(UiMessage::describe("unmodified raw diagnostic").is_none());
        let outcome = UiMessage::describe(ui_text!("backend.completedWithoutHistory")).unwrap();
        assert_eq!(outcome.key, "backend.completedWithoutHistory");
    }
}
