//! A JSON file someone else owns (`.mcp.json`, `.claude/settings.local.json`), edited in
//! place: its keys keep the order they were written in, so an edit changes only what it
//! means to change. serde_json sorts object keys, and jev's own wire formats rely on that,
//! so these files get their own order-keeping value instead of a crate-wide setting.

use indexmap::IndexMap;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::ser::PrettyFormatter;
use serde::ser::{SerializeMap, SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::path::Path;

use kael_shared::infrastructure::settings_file;

/// A JSON value whose objects keep their key order.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(serde_json::Number),
    String(String),
    Array(Vec<Json>),
    Object(IndexMap<String, Json>),
}

impl Json {
    /// An empty object.
    pub fn object() -> Self {
        Self::Object(IndexMap::new())
    }

    /// The object's entries, when this is an object.
    pub fn as_object_mut(&mut self) -> Option<&mut IndexMap<String, Json>> {
        match self {
            Self::Object(map) => Some(map),
            _ => None,
        }
    }

    /// The array's items, when this is an array.
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Json>> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    /// The text, when this is a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s),
            _ => None,
        }
    }
}

impl From<&str> for Json {
    fn from(s: &str) -> Self {
        Self::String(s.to_string())
    }
}

impl From<String> for Json {
    fn from(s: String) -> Self {
        Self::String(s)
    }
}

impl<K: Into<String>> FromIterator<(K, Json)> for Json {
    fn from_iter<I: IntoIterator<Item = (K, Json)>>(entries: I) -> Self {
        Self::Object(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }
}

impl Serialize for Json {
    fn serialize<S: Serializer>(&self, out: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => out.serialize_unit(),
            Self::Bool(b) => out.serialize_bool(*b),
            Self::Number(n) => n.serialize(out),
            Self::String(s) => out.serialize_str(s),
            Self::Array(items) => {
                let mut seq = out.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Self::Object(map) => {
                let mut obj = out.serialize_map(Some(map.len()))?;
                for (k, v) in map {
                    obj.serialize_entry(k, v)?;
                }
                obj.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        input.deserialize_any(JsonVisitor)
    }
}

struct JsonVisitor;

impl<'de> Visitor<'de> for JsonVisitor {
    type Value = Json;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_unit<E: de::Error>(self) -> Result<Json, E> {
        Ok(Json::Null)
    }
    fn visit_bool<E: de::Error>(self, b: bool) -> Result<Json, E> {
        Ok(Json::Bool(b))
    }
    fn visit_i64<E: de::Error>(self, n: i64) -> Result<Json, E> {
        Ok(Json::Number(n.into()))
    }
    fn visit_u64<E: de::Error>(self, n: u64) -> Result<Json, E> {
        Ok(Json::Number(n.into()))
    }
    fn visit_f64<E: de::Error>(self, n: f64) -> Result<Json, E> {
        serde_json::Number::from_f64(n).map(Json::Number).ok_or_else(|| E::custom("a number JSON cannot hold"))
    }
    fn visit_str<E: de::Error>(self, s: &str) -> Result<Json, E> {
        Ok(Json::String(s.to_string()))
    }
    fn visit_string<E: de::Error>(self, s: String) -> Result<Json, E> {
        Ok(Json::String(s))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Json::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
        let mut entries = IndexMap::new();
        while let Some((k, v)) = map.next_entry::<String, Json>()? {
            if entries.contains_key(&k) {
                return Err(de::Error::custom(format!("{k} is in it twice")));
            }
            entries.insert(k, v);
        }
        Ok(Json::Object(entries))
    }
}

/// Changes the JSON object in `file` with `edit`, which gets an empty one when the file is missing
/// or blank. Refuses a file that is not JSON or not an object. Written pretty-printed, as
/// deep as it was indented and with its line ends, and a final newline.
/// Only its owner reads a file of the person's `own`.
pub fn update(file: &Path, own: bool, edit: impl FnOnce(&mut IndexMap<String, Json>) -> Result<(), String>) -> Result<(), String> {
    settings_file::update(file, own, |text| {
        let mut root = match text.trim() {
            "" => Json::object(),
            text => serde_json::from_str::<Json>(text).map_err(|e| format!("{} is not valid JSON: {e}", file.display()))?,
        };
        edit(root.as_object_mut().ok_or_else(|| format!("{} is not a JSON object", file.display()))?)?;
        let mut out = Vec::new();
        root.serialize(&mut serde_json::Serializer::with_formatter(&mut out, PrettyFormatter::with_indent(indent(text).as_bytes()))).map_err(|e| e.to_string())?;
        let new = String::from_utf8(out).map_err(|e| e.to_string())? + "\n";
        Ok(if text.contains("\r\n") { new.replace('\n', "\r\n") } else { new })
    })
}

/// What the first indented line of `text` starts with; two spaces when there is none.
fn indent(text: &str) -> &str {
    let spaces = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    text.lines().find(|line| spaces(line) > 0 && spaces(line) < line.len()).map_or("  ", |line| &line[..spaces(line)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_trip_keeps_key_order_and_every_kind_of_value() {
        let text = r#"{"zeta":1,"alpha":{"y":[true,null,"s"],"b":2.5},"mid":-3}"#;
        let v: Json = serde_json::from_str(text).unwrap();
        assert_eq!(serde_json::to_string(&v).unwrap(), text);
    }

    #[test]
    fn a_missing_or_blank_file_is_an_empty_object_and_a_list_is_refused() {
        let dir = std::env::temp_dir().join(format!("jev-json-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let put = |name: &str| update(&dir.join(name), false, |root| root.insert("b".into(), Json::from("x")).map_or(Ok(()), |_| Err("there already".into())));
        put("sub/none.json").unwrap();
        std::fs::write(dir.join("blank.json"), "  \n").unwrap();
        put("blank.json").unwrap();
        for file in ["sub/none.json", "blank.json"] {
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), "{\n  \"b\": \"x\"\n}\n");
        }
        std::fs::write(dir.join("deep.json"), "{\n    \"a\": 1\n}").unwrap();
        put("deep.json").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("deep.json")).unwrap(), "{\n    \"a\": 1,\n    \"b\": \"x\"\n}\n");
        std::fs::write(dir.join("dos.json"), "{\r\n  \"a\": 1\r\n}\r\n").unwrap();
        put("dos.json").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("dos.json")).unwrap(), "{\r\n  \"a\": 1,\r\n  \"b\": \"x\"\r\n}\r\n");
        assert_eq!(put("blank.json"), Err("there already".into()));
        std::fs::write(dir.join("list.json"), "[1]").unwrap();
        assert!(put("list.json").unwrap_err().contains("not a JSON object"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
