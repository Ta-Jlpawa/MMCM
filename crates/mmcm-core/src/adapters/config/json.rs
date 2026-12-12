use std::collections::HashSet;

use serde_json::Value;

use super::{ConfigError, LocatedEntry, MAX_DEPTH, ParsedConfig, scalar_kind};
use crate::domain::{ConfigEntry, ConfigReadOnlyReason, ConfigValue, ConfigValueKind};

pub(super) fn parse(text: &str) -> Result<ParsedConfig, ConfigReadOnlyReason> {
    let value: Value =
        serde_json::from_str(text).map_err(|_| ConfigReadOnlyReason::InvalidSyntax)?;
    if !value.is_object() {
        return Err(ConfigReadOnlyReason::UnsupportedStructure);
    }
    let mut scanner = Scanner {
        text,
        cursor: 0,
        entries: Vec::new(),
    };
    scanner.value(&mut Vec::new(), true, 0)?;
    Ok(ParsedConfig {
        entries: scanner.entries,
    })
}

pub(super) fn literal(raw: &str) -> Result<LocatedEntry, ConfigError> {
    let value: Value = serde_json::from_str(raw).map_err(|_| ConfigError::InvalidReplacement)?;
    let kind = kind(&value, raw);
    if !scalar_kind(kind) || raw.trim() != raw {
        return Err(ConfigError::InvalidReplacement);
    }
    Ok(LocatedEntry {
        entry: ConfigEntry {
            path: Vec::new(),
            value: ConfigValue {
                kind,
                raw: raw.to_owned(),
            },
            editable: true,
        },
        span: 0..raw.len(),
        semantic: value.to_string(),
    })
}

fn kind(value: &Value, raw: &str) -> ConfigValueKind {
    match value {
        Value::String(_) => ConfigValueKind::String,
        Value::Bool(_) => ConfigValueKind::Boolean,
        Value::Number(_) if !raw.contains(['.', 'e', 'E']) => ConfigValueKind::Integer,
        Value::Number(_) => ConfigValueKind::Float,
        Value::Null => ConfigValueKind::Null,
        Value::Array(_) => ConfigValueKind::Array,
        Value::Object(_) => ConfigValueKind::Object,
    }
}

// serde_json 负责严格语法校验；扫描器仅定位原文区间并检查解码后的重复键。
struct Scanner<'a> {
    text: &'a str,
    cursor: usize,
    entries: Vec<LocatedEntry>,
}

pub(super) fn simple_elements(
    text: &str,
) -> Option<Vec<(std::ops::Range<usize>, ConfigValueKind, String)>> {
    let mut scanner = Scanner {
        text,
        cursor: 1,
        entries: vec![],
    };
    let mut items = Vec::new();
    loop {
        scanner.whitespace();
        if text.as_bytes().get(scanner.cursor) == Some(&b']') {
            break;
        }
        let start = scanner.cursor;
        scanner.value(&mut vec![], false, 0).ok()?;
        let end = scanner.cursor;
        let raw = &text[start..end];
        let v: Value = serde_json::from_str(raw).ok()?;
        let kind = kind(&v, raw);
        if !scalar_kind(kind) {
            return None;
        }
        items.push((start..end, kind, v.as_str().unwrap_or(raw).to_owned()));
        scanner.whitespace();
        if text.as_bytes().get(scanner.cursor) == Some(&b',') {
            scanner.cursor += 1;
        }
    }
    Some(items)
}

impl Scanner<'_> {
    fn whitespace(&mut self) {
        while self
            .text
            .as_bytes()
            .get(self.cursor)
            .is_some_and(u8::is_ascii_whitespace)
        {
            self.cursor += 1;
        }
    }

    fn string_end(&mut self) {
        self.cursor += 1;
        while let Some(byte) = self.text.as_bytes().get(self.cursor) {
            match byte {
                b'\\' => self.cursor += 2,
                b'"' => {
                    self.cursor += 1;
                    break;
                }
                _ => self.cursor += 1,
            }
        }
    }

    fn value(
        &mut self,
        path: &mut Vec<String>,
        collect: bool,
        depth: usize,
    ) -> Result<(), ConfigReadOnlyReason> {
        if depth > MAX_DEPTH {
            return Err(ConfigReadOnlyReason::ResourceLimit);
        }
        self.whitespace();
        let start = self.cursor;
        match self.text.as_bytes().get(self.cursor) {
            Some(b'{') => {
                self.cursor += 1;
                self.whitespace();
                let mut keys = HashSet::new();
                while self.text.as_bytes().get(self.cursor) != Some(&b'}') {
                    self.whitespace();
                    let key_start = self.cursor;
                    self.string_end();
                    let key: String = serde_json::from_str(&self.text[key_start..self.cursor])
                        .map_err(|_| ConfigReadOnlyReason::InvalidSyntax)?;
                    if !keys.insert(key.clone()) {
                        return Err(ConfigReadOnlyReason::DuplicateKey);
                    }
                    self.whitespace();
                    self.cursor += 1;
                    path.push(key);
                    self.value(path, collect, depth + 1)?;
                    path.pop();
                    self.whitespace();
                    if self.text.as_bytes().get(self.cursor) == Some(&b',') {
                        self.cursor += 1;
                    }
                }
                self.cursor += 1;
                if keys.is_empty() && collect && !path.is_empty() {
                    self.record(path, start)?;
                }
            }
            Some(b'[') => {
                self.cursor += 1;
                self.whitespace();
                while self.text.as_bytes().get(self.cursor) != Some(&b']') {
                    self.value(path, false, depth + 1)?;
                    self.whitespace();
                    if self.text.as_bytes().get(self.cursor) == Some(&b',') {
                        self.cursor += 1;
                    }
                }
                self.cursor += 1;
                if collect {
                    self.record(path, start)?;
                }
            }
            Some(b'"') => {
                self.string_end();
                if collect {
                    self.record(path, start)?;
                }
            }
            Some(_) => {
                while self
                    .text
                    .as_bytes()
                    .get(self.cursor)
                    .is_some_and(|byte| !byte.is_ascii_whitespace() && !b",]}".contains(byte))
                {
                    self.cursor += 1;
                }
                if collect {
                    self.record(path, start)?;
                }
            }
            None => return Err(ConfigReadOnlyReason::InvalidSyntax),
        }
        Ok(())
    }

    fn record(&mut self, path: &[String], start: usize) -> Result<(), ConfigReadOnlyReason> {
        let raw = &self.text[start..self.cursor];
        let value: Value =
            serde_json::from_str(raw).map_err(|_| ConfigReadOnlyReason::InvalidSyntax)?;
        let kind = kind(&value, raw);
        self.entries.push(LocatedEntry {
            entry: ConfigEntry {
                path: path.to_vec(),
                value: ConfigValue {
                    kind,
                    raw: raw.to_owned(),
                },
                editable: scalar_kind(kind),
            },
            span: start..self.cursor,
            semantic: value.to_string(),
        });
        Ok(())
    }
}
