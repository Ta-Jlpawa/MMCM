use std::collections::BTreeMap;
use toml_edit::{Document, Item, Table, Value};

use super::{ConfigError, LocatedEntry, MAX_DEPTH, ParsedConfig, scalar_kind};
use crate::domain::{ConfigEntry, ConfigReadOnlyReason, ConfigValue, ConfigValueKind};

pub(super) fn parse(text: &str) -> Result<ParsedConfig, ConfigReadOnlyReason> {
    let document = Document::parse(text).map_err(|_| ConfigReadOnlyReason::InvalidSyntax)?;
    let mut entries = Vec::new();
    walk_table(document.as_table(), &mut Vec::new(), text, &mut entries, 0)?;
    Ok(ParsedConfig { entries })
}

pub(super) fn literal(raw: &str) -> Result<LocatedEntry, ConfigError> {
    let prefix = "value = ";
    let text = format!("{prefix}{raw}");
    let parsed = parse(&text).map_err(|_| ConfigError::InvalidReplacement)?;
    let mut entries = parsed.entries;
    if entries.len() != 1 {
        return Err(ConfigError::InvalidReplacement);
    }
    let entry = entries.pop().ok_or(ConfigError::InvalidReplacement)?;
    if entry.entry.path != ["value"]
        || !entry.entry.editable
        || entry.span != (prefix.len()..text.len())
    {
        return Err(ConfigError::InvalidReplacement);
    }
    Ok(entry)
}

fn walk_table(
    table: &Table,
    path: &mut Vec<String>,
    text: &str,
    entries: &mut Vec<LocatedEntry>,
    depth: usize,
) -> Result<(), ConfigReadOnlyReason> {
    if depth > MAX_DEPTH {
        return Err(ConfigReadOnlyReason::ResourceLimit);
    }
    for (key, item) in table.iter() {
        path.push(key.to_owned());
        match item {
            Item::Table(table) => walk_table(table, path, text, entries, depth + 1)?,
            Item::Value(value) => walk_value(value, path, text, entries, depth + 1)?,
            Item::ArrayOfTables(array) => {
                let span = array
                    .span()
                    .ok_or(ConfigReadOnlyReason::UnsupportedStructure)?;
                entries.push(LocatedEntry {
                    entry: ConfigEntry {
                        path: path.clone(),
                        value: ConfigValue {
                            kind: ConfigValueKind::Array,
                            raw: text[span.clone()].to_owned(),
                        },
                        editable: false,
                    },
                    semantic: serde_json::Value::Array(array.iter().map(table_semantic).collect())
                        .to_string(),
                    span,
                });
            }
            Item::None => return Err(ConfigReadOnlyReason::UnsupportedStructure),
        }
        path.pop();
    }
    Ok(())
}

fn walk_value(
    value: &Value,
    path: &mut Vec<String>,
    text: &str,
    entries: &mut Vec<LocatedEntry>,
    depth: usize,
) -> Result<(), ConfigReadOnlyReason> {
    if depth > MAX_DEPTH {
        return Err(ConfigReadOnlyReason::ResourceLimit);
    }
    if let Value::InlineTable(table) = value
        && !table.is_empty()
    {
        for (key, value) in table.iter() {
            path.push(key.to_owned());
            walk_value(value, path, text, entries, depth + 1)?;
            path.pop();
        }
        return Ok(());
    }
    let span = value
        .span()
        .ok_or(ConfigReadOnlyReason::UnsupportedStructure)?;
    let (kind, semantic, supported) = match value {
        Value::String(value) => (ConfigValueKind::String, value.value().clone(), true),
        Value::Boolean(value) => (ConfigValueKind::Boolean, value.value().to_string(), true),
        Value::Integer(value) => (ConfigValueKind::Integer, value.value().to_string(), true),
        Value::Float(value) => (
            ConfigValueKind::Float,
            value.value().to_string(),
            value.value().is_finite(),
        ),
        Value::Datetime(_) => (
            ConfigValueKind::Datetime,
            text[span.clone()].to_owned(),
            false,
        ),
        Value::Array(_) => (
            ConfigValueKind::Array,
            value_semantic(value).to_string(),
            false,
        ),
        Value::InlineTable(_) => (
            ConfigValueKind::Object,
            text[span.clone()].to_owned(),
            false,
        ),
    };
    entries.push(LocatedEntry {
        entry: ConfigEntry {
            path: path.clone(),
            value: ConfigValue {
                kind,
                raw: text[span.clone()].to_owned(),
            },
            editable: supported && scalar_kind(kind),
        },
        span,
        semantic,
    });
    Ok(())
}

fn table_semantic(table: &Table) -> serde_json::Value {
    let values: BTreeMap<_, _> = table
        .iter()
        .map(|(key, item)| {
            let semantic = match item {
                Item::Value(value) => value_semantic(value),
                Item::Table(table) => table_semantic(table),
                Item::ArrayOfTables(array) => {
                    serde_json::Value::Array(array.iter().map(table_semantic).collect())
                }
                Item::None => serde_json::Value::Null,
            };
            (key.to_owned(), semantic)
        })
        .collect();
    serde_json::Value::Object(values.into_iter().collect())
}

fn value_semantic(value: &Value) -> serde_json::Value {
    match value {
        Value::String(value) => serde_json::json!(["string", value.value()]),
        Value::Boolean(value) => serde_json::json!(["boolean", value.value()]),
        Value::Integer(value) => serde_json::json!(["integer", value.value().to_string()]),
        Value::Float(value) => serde_json::json!(["float", value.value().to_string()]),
        Value::Datetime(value) => serde_json::json!(["datetime", value.value().to_string()]),
        Value::Array(array) => serde_json::Value::Array(array.iter().map(value_semantic).collect()),
        Value::InlineTable(table) => {
            let values: BTreeMap<_, _> = table
                .iter()
                .map(|(key, value)| (key.to_owned(), value_semantic(value)))
                .collect();
            serde_json::Value::Object(values.into_iter().collect())
        }
    }
}
