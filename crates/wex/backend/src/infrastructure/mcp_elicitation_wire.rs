//! The MCP elicitation a server sends through a provider CLI (Claude's control request,
//! Codex's `mcpServer/elicitation/request`) and the MCP result that answers it. Both CLIs
//! pass MCP's own `requestedSchema` and `ElicitResult` through, so this is shared.

use serde_json::{json, Value};
use crate::{ElicitationKind, ElicitationField, ElicitationAnswer, ElicitationChoice, ElicitationValue, FieldKind};

/// What the person is asked for: a form from `schema` (fields in `order` first), a link to
/// open, or why it cannot be shown.
pub(crate) fn kind(mode: &str, schema: &Value, order: &Value, url: Option<&str>) -> ElicitationKind {
    match mode {
        "form" => form(schema, order).map(ElicitationKind::Form),
        "url" => url.filter(|u| u.starts_with("https://") || u.starts_with("http://"))
            .map(|u| ElicitationKind::Url(u.into())).ok_or_else(|| "The server supplied an unsupported URL".into()),
        _ => Err("This elicitation mode is not supported".into()),
    }.unwrap_or_else(ElicitationKind::Unsupported)
}

fn form(schema: &Value, order: &Value) -> Result<Vec<ElicitationField>, String> {
    if schema["type"] != "object" { return Err("The server requested an unsupported form schema".into()); }
    if ["oneOf", "anyOf", "allOf", "$ref"].iter().any(|key| schema.get(key).is_some()) {
        return Err("The form uses unsupported schema composition".into());
    }
    let empty = serde_json::Map::new();
    let properties = match schema.get("properties") {
        Some(p) => p.as_object().ok_or("The form properties are invalid")?,
        None => &empty,
    };
    let required: Vec<&str> = match schema.get("required") {
        None => Vec::new(),
        Some(r) => r.as_array().ok_or("The required fields are invalid")?.iter()
            .map(|v| v.as_str().ok_or("A required field name is invalid")).collect::<Result<_, _>>()?,
    };
    if required.iter().any(|name| !properties.contains_key(*name)) { return Err("A required field has no schema".into()); }
    let mut names: Vec<&str> = order.as_array().map(|a| a.iter().filter_map(Value::as_str).filter(|n| properties.contains_key(*n)).collect()).unwrap_or_default();
    for name in properties.keys() {
        if !names.contains(&name.as_str()) { names.push(name); }
    }
    let mut fields = Vec::new();
    for name in names {
        if fields.iter().any(|f: &ElicitationField| f.name == name) { continue; }
        let p = &properties[name];
        if p.get("oneOf").is_some() && p["type"] != "string" {
            return Err(format!("The field {name} uses unsupported composition"));
        }
        if ["anyOf", "allOf", "$ref", "pattern", "not", "if", "exclusiveMinimum", "exclusiveMaximum", "multipleOf"].iter().any(|key| p.get(key).is_some()) {
            return Err(format!("The field {name} uses an unsupported schema"));
        }
        let kind = match p["type"].as_str() {
            Some("string") if p.get("oneOf").is_some() || p.get("enumNames").is_some() => FieldKind::LabeledChoice(choices(p)?),
            Some("string") if p.get("enum").is_some() => {
                let choices = p["enum"].as_array().ok_or("Invalid choices")?.iter().map(|v| v.as_str().map(String::from).ok_or("Invalid choice")).collect::<Result<Vec<_>, _>>()?;
                if choices.is_empty() { return Err("The server supplied no choices".into()); }
                FieldKind::Choice(choices)
            }
            Some("string") => FieldKind::Text,
            Some("boolean") => FieldKind::Boolean,
            Some("integer") => FieldKind::Integer,
            Some("number") => FieldKind::Number,
            Some("array") if valid_multi_items(&p["items"]) => FieldKind::MultiChoice { choices: choices(&p["items"])?,
                min: count(p, "minItems")?, max: count(p, "maxItems")? },
            _ => return Err(format!("The field {name} uses an unsupported type")),
        };
        let default = default_text(p.get("default"), &kind)?;
        let field = ElicitationField {
            name: name.into(), title: p["title"].as_str().unwrap_or(name).into(),
            description: p["description"].as_str().unwrap_or("").into(),
            required: required.contains(&name), kind, default,
            min: p["minimum"].as_f64(), max: p["maximum"].as_f64(),
            min_length: p["minLength"].as_u64().and_then(|n| usize::try_from(n).ok()),
            max_length: p["maxLength"].as_u64().and_then(|n| usize::try_from(n).ok()),
        };
        if let FieldKind::MultiChoice { min: Some(min), max: Some(max), .. } = &field.kind {
            if min > max { return Err("Invalid selection bounds".into()); }
        }
        if p.get("default").is_some() {
            let mut required = field.clone();
            required.required = true;
            required.parse(&field.default).map_err(|e| format!("Invalid default for {name}: {e}"))?;
        }
        fields.push(field);
    }
    Ok(fields)
}
fn count(schema: &Value, key: &str) -> Result<Option<usize>, String> {
    schema.get(key).map(|v| v.as_u64().and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| format!("Invalid {key}"))).transpose()
}

fn valid_multi_items(items: &Value) -> bool {
    let Some(obj) = items.as_object() else { return false };
    if obj.keys().any(|k| !matches!(k.as_str(), "type" | "enum" | "enumNames" | "anyOf" | "oneOf")) {
        return false;
    }
    items["type"] == "string" || (items.get("type").is_none() && items.get("anyOf").is_some())
}

fn choices(schema: &Value) -> Result<Vec<ElicitationChoice>, String> {
    let modes = usize::from(schema.get("enum").is_some())
        + usize::from(schema.get("oneOf").is_some())
        + usize::from(schema.get("anyOf").is_some());
    if modes != 1 { return Err("Unsupported choice composition".into()); }
    let result = if let Some(values) = schema.get("enum") {
        let values = values.as_array().ok_or("Invalid choices")?;
        let labels = schema.get("enumNames").map(|l| l.as_array().ok_or("Invalid choice labels")).transpose()?;
        if labels.is_some_and(|l| l.len() != values.len()) { return Err("Choice labels do not match values".into()); }
        values.iter().enumerate().map(|(i, v)| {
            let value = v.as_str().ok_or("Invalid choice value")?.to_string();
            let label = labels.map(|l| l[i].as_str().ok_or("Invalid choice label")).transpose()?.unwrap_or(&value).to_string();
            Ok(ElicitationChoice { value, label })
        }).collect::<Result<Vec<_>, String>>()?
    } else {
        let variants = schema.get("oneOf").or_else(|| schema.get("anyOf")).and_then(Value::as_array).ok_or("Unsupported choices")?;
        variants.iter().map(|v| {
            if v.as_object().is_none_or(|o| o.keys().any(|k| !matches!(k.as_str(), "const" | "title"))) {
                return Err("Unsupported choice composition".into());
            }
            let value = v["const"].as_str().ok_or("Invalid choice value")?.to_string();
            let label = v["title"].as_str().unwrap_or(&value).to_string();
            Ok(ElicitationChoice { value, label })
        }).collect::<Result<Vec<_>, String>>()?
    };
    let mut values = std::collections::HashSet::new();
    if result.is_empty() || result.iter().any(|c| !values.insert(&c.value)) { return Err("Empty or duplicate choices".into()); }
    Ok(result)
}

fn default_text(value: Option<&Value>, kind: &FieldKind) -> Result<String, String> {
    let Some(value) = value else { return Ok(String::new()) };
    match (kind, value) {
        (FieldKind::MultiChoice { choices, .. }, Value::Array(values)) => values.iter().map(|v| {
            choices.iter().position(|c| v.as_str() == Some(&c.value)).map(|n| (n + 1).to_string()).ok_or("Invalid default choice".to_string())
        }).collect::<Result<Vec<_>, _>>().map(|v| v.join(" ")),
        (FieldKind::Text | FieldKind::Choice(_) | FieldKind::LabeledChoice(_), Value::String(s)) => Ok(s.clone()),
        (FieldKind::Boolean, Value::Bool(_)) | (FieldKind::Integer | FieldKind::Number, Value::Number(_)) => Ok(value.to_string()),
        _ => Err("Unsupported default value".into()),
    }
}

/// MCP's `ElicitResult` for `answer`: the action, and the form's contents when accepted.
pub(crate) fn result(kind: &ElicitationKind, answer: &ElicitationAnswer) -> Value {
    match answer {
        ElicitationAnswer::Accept(fields) => {
            let content: serde_json::Map<String, Value> = fields.iter().map(|(name, value)| {
                let value = match value {
                    ElicitationValue::Text(s) => json!(s), ElicitationValue::Boolean(b) => json!(b),
                    ElicitationValue::Texts(values) => json!(values),
                    ElicitationValue::Integer(n) => json!(n), ElicitationValue::Number(n) => json!(n),
                };
                (name.clone(), value)
            }).collect();
            match kind { ElicitationKind::Url(_) => json!({"action":"accept"}), _ => json!({"action":"accept","content":content}) }
        }
        ElicitationAnswer::Decline => json!({"action":"decline"}),
        ElicitationAnswer::Cancel => json!({"action":"cancel"}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(schema: Value) -> ElicitationField {
        let ElicitationKind::Form(mut fields) = kind("form", &json!({"type":"object", "properties":{"choice":schema}, "required":["choice"]}), &Value::Null, None) else { panic!("unsupported") };
        fields.remove(0)
    }

    #[test]
    fn labeled_single_choices_keep_values_separate_from_display_text() {
        let f = field(json!({"type":"string","oneOf":[{"const":"prod","title":"Production"},{"const":"dev","title":"Development"}]}));
        assert_eq!(f.parse("prod"), Ok(Some(ElicitationValue::Text("prod".into()))));
        assert!(f.parse("Production").is_err());
        assert!(matches!(&f.kind, FieldKind::LabeledChoice(c) if c[0].label == "Production"));
        let f = field(json!({"type":"string","enum":["prod"],"enumNames":["Production"]}));
        assert!(matches!(f.kind, FieldKind::LabeledChoice(_)));
    }

    #[test]
    fn multi_choices_preserve_commas_defaults_and_selection_constraints() {
        let f = field(json!({"type":"array","items":{"type":"string","anyOf":[{"const":"a,b","title":"First"},{"const":"c","title":"Second"}]},"minItems":1,"maxItems":2,"default":["a,b"]}));
        assert_eq!(f.default, "1");
        let answer = f.parse("1 2").unwrap().unwrap();
        assert_eq!(answer, ElicitationValue::Texts(vec!["a,b".into(),"c".into()]));
        assert_eq!(result(&ElicitationKind::Form(vec![f.clone()]), &ElicitationAnswer::Accept(vec![("choice".into(),answer)]))["content"], json!({"choice":["a,b","c"]}));
        for invalid in ["", "1 1", "0", "3", "First"] { assert!(f.parse(invalid).is_err(), "{invalid}"); }
        let mut optional = f;
        optional.required = false;
        assert_eq!(optional.parse(""), Ok(None));
        let canonical = field(json!({"type":"array","items":{"anyOf":[{"const":"red","title":"Red"},{"const":"blue","title":"Blue"}]},"minItems":1,"maxItems":2,"default":["red"]}));
        assert_eq!(canonical.default, "1");
        assert_eq!(canonical.parse("1 2"), Ok(Some(ElicitationValue::Texts(vec!["red".into(), "blue".into()]))));
    }

    #[test]
    fn unsupported_composition_and_invalid_choice_labels_are_explicit() {
        for schema in [json!({"type":"string","oneOf":[{"const":"a","minLength":2}]}),
            json!({"type":"string","enum":["a"],"oneOf":[{"const":"a","title":"A"}]}),
            json!({"type":"string","enum":["a"],"enumNames":[]}),
            json!({"type":"array","items":{"type":"object"}}),
            json!({"type":"array","items":{"anyOf":[{"const":"a","title":"A"}],"minLength":2}}),
            json!({"type":"boolean","oneOf":[]}),
            json!({"type":"boolean","default":"false"}),
            json!({"type":"array","items":{"type":"string","enum":["a"]},"default":"1"}),
            json!({"type":"number","exclusiveMinimum":1})] {
            assert!(matches!(kind("form", &json!({"type":"object","properties":{"x":schema}}), &Value::Null, None), ElicitationKind::Unsupported(_)));
        }
    }
}
