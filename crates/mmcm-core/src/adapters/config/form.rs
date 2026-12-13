use super::{ConfigFormat, ConfigValueKind, MAX_CONFIG_BYTES, json, parse};
use crate::domain::ConfigReadOnlyReason;
use serde::Serialize;
use std::collections::BTreeMap;
use toml_edit::{Document, Item, Table, Value};

#[derive(Serialize)]
pub struct Element {
    pub start: usize,
    pub end: usize,
    pub value: String,
    pub kind: ConfigValueKind,
}
#[derive(Serialize)]
pub struct Field {
    pub path: Vec<String>,
    pub scalar: Element,
    pub comment: String,
    pub items: Option<Vec<Element>>,
    pub editable: bool,
}
#[derive(Serialize)]
pub struct Section {
    pub path: Vec<String>,
    pub comment: String,
}
#[derive(Default, Serialize)]
pub struct Form {
    pub fields: Vec<Field>,
    pub sections: Vec<Section>,
    pub error: Option<String>,
}

fn plain(text: &str) -> Result<&str, String> {
    if text.len() > MAX_CONFIG_BYTES || text.contains('\0') {
        return Err(ui_text!("errors.onlyUTF8TextUpTo5").into());
    }
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

pub fn validate(format: ConfigFormat, text: &str) -> Result<(), String> {
    let text = plain(text)?;
    match format {
        ConfigFormat::Json => {
            serde_json::from_str::<serde_json::Value>(text)
                .map_err(|e| format!(ui_text!("errors.jsonSyntaxError"), e = e))?;
        }
        ConfigFormat::Toml => {
            Document::parse(text)
                .map_err(|e| format!(ui_text!("errors.tomlSyntaxError"), e = e))?;
        }
        ConfigFormat::Text => {}
    }
    Ok(())
}

fn comments(text: &str, start: usize, end: usize) -> String {
    let prior = &text[..start];
    let line = prior.rfind('\n').map_or(0, |p| p + 1);
    let mut lines = Vec::new();
    for s in text[..line].lines().rev() {
        if let Some(comment) = s.trim_start().strip_prefix('#') {
            lines.push(comment.trim());
        } else {
            break;
        }
    }
    lines.reverse();
    if let Some(last) = text[end..]
        .lines()
        .next()
        .and_then(|s| s.trim_start().strip_prefix('#'))
    {
        lines.push(last.trim());
    }
    lines.join("\n")
}

fn section_notes(text: &str, table: &Table, path: &mut Vec<String>, notes: &mut Vec<Section>) {
    for (key, item) in table.iter() {
        if let Item::Table(child) = item {
            path.push(key.to_owned());
            if let Some(span) = child.span() {
                let line = &text[span.start..].lines().next().unwrap_or("");
                if line.starts_with('[') {
                    // 跳过引号内的括号以及表头之后的注释。
                    let mut quote = None;
                    let mut escaped = false;
                    let mut end = span.start;
                    for (i, ch) in line.char_indices() {
                        if escaped {
                            escaped = false;
                        } else if quote == Some('"') && ch == '\\' {
                            escaped = true;
                        } else if quote == Some(ch) {
                            quote = None;
                        } else if quote.is_none() {
                            if matches!(ch, '\'' | '"') {
                                quote = Some(ch);
                            }
                            if ch == ']' {
                                end += i + 1;
                                break;
                            }
                        }
                    }
                    notes.push(Section {
                        path: path.clone(),
                        comment: comments(text, span.start, end),
                    });
                }
            }
            section_notes(text, child, path, notes);
            path.pop();
        }
    }
}

fn list(raw: &str, base: usize, format: ConfigFormat) -> Option<Vec<Element>> {
    let mut result = Vec::new();
    if !raw.starts_with('[') {
        return None;
    }
    match format {
        ConfigFormat::Toml => {
            let wrapped = format!("x={raw}");
            let doc = Document::parse(wrapped.as_str()).ok()?;
            for v in doc.get("x")?.as_array()?.iter() {
                let span = v.span()?;
                let (kind, value) = match v {
                    Value::String(s) => (ConfigValueKind::String, s.value().clone()),
                    Value::Boolean(b) => (ConfigValueKind::Boolean, b.value().to_string()),
                    Value::Integer(_) => {
                        (ConfigValueKind::Integer, wrapped[span.clone()].to_owned())
                    }
                    Value::Float(f) if f.value().is_finite() => {
                        (ConfigValueKind::Float, wrapped[span.clone()].to_owned())
                    }
                    _ => return None,
                };
                result.push(Element {
                    start: base + span.start - 2,
                    end: base + span.end - 2,
                    kind,
                    value,
                });
            }
        }
        ConfigFormat::Json => {
            for (span, kind, value) in json::simple_elements(raw)? {
                result.push(Element {
                    start: base + span.start,
                    end: base + span.end,
                    kind,
                    value,
                });
            }
        }
        _ => return None,
    }
    let family = |kind| {
        if kind == ConfigValueKind::Float {
            ConfigValueKind::Integer
        } else {
            kind
        }
    };
    if result
        .iter()
        .any(|e| family(e.kind) != family(result[0].kind))
    {
        return None;
    }
    Some(result)
}

pub fn inspect(format: ConfigFormat, source: &str) -> Form {
    match fields(format, source) {
        Ok(f) => f,
        Err(error) => Form {
            error: Some(error),
            ..Default::default()
        },
    }
}
fn fields(format: ConfigFormat, source: &str) -> Result<Form, String> {
    let text = plain(source)?;
    if format == ConfigFormat::Text {
        return Err(ui_text!("errors.textOnlySyntaxCheckingIsUnavailable").into());
    }
    let parsed = parse(format, text).map_err(|reason| {
        validate(format, text)
            .err()
            .unwrap_or_else(|| match reason {
                ConfigReadOnlyReason::DuplicateKey => {
                    ui_text!("errors.duplicateKeysCheckInTextMode").into()
                }
                ConfigReadOnlyReason::ResourceLimit => {
                    ui_text!("errors.configurationExceedsFormLimitsUseTextMode").into()
                }
                _ => ui_text!("errors.thisDocumentSupportsTextEditingOnly").into(),
            })
    })?;
    let mut form = Form::default();
    if format == ConfigFormat::Toml {
        let doc = Document::parse(text).map_err(|e| e.to_string())?;
        section_notes(text, doc.as_table(), &mut Vec::new(), &mut form.sections);
    }
    let mut offsets = BTreeMap::<usize, usize>::new();
    for located in parsed.entries {
        let span = located.span;
        let entry = located.entry;
        let items = if entry.value.kind == ConfigValueKind::Array {
            list(&entry.value.raw, span.start, format)
        } else {
            None
        };
        let value = if entry.value.kind == ConfigValueKind::String {
            if format == ConfigFormat::Toml {
                located.semantic
            } else {
                serde_json::from_str(&entry.value.raw).map_err(|e| e.to_string())?
            }
        } else if entry.editable {
            entry.value.raw
        } else {
            String::new()
        };
        let scalar = Element {
            start: span.start,
            end: span.end,
            kind: entry.value.kind,
            value,
        };
        for e in std::iter::once(&scalar).chain(items.iter().flatten()) {
            offsets.insert(e.start, 0);
            offsets.insert(e.end, 0);
        }
        form.fields.push(Field {
            path: entry.path,
            scalar,
            editable: entry.editable || items.is_some(),
            items,
            comment: if format == ConfigFormat::Toml {
                comments(text, span.start, span.end)
            } else {
                String::new()
            },
        });
    }
    // Rust 解析器使用字节位置；WebView 字符串按 UTF-16 编址。
    let mut last = 0;
    let mut units = usize::from(source.len() != text.len());
    for (&byte, pos) in &mut offsets {
        units += text[last..byte].encode_utf16().count();
        *pos = units;
        last = byte;
    }
    for field in &mut form.fields {
        for e in std::iter::once(&mut field.scalar).chain(field.items.iter_mut().flatten()) {
            e.start = offsets[&e.start];
            e.end = offsets[&e.end];
        }
    }
    form.fields.sort_by_key(|field| field.scalar.start);
    Ok(form)
}
