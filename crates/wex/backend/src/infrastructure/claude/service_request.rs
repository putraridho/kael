//! What Kael takes out of a request that `claude` makes for another service: the parts that say who
//! the person is.

use serde::de::{Deserializer, Error, MapAccess, Visitor};
use serde_json::value::RawValue;

/// The fields of a JSON object in their order, each value as it was written: a service that caches
/// prompts by their beginning must see the same bytes again.
struct Fields(Vec<(String, Box<RawValue>)>);

impl<'de> serde::Deserialize<'de> for Fields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;
        impl<'de> Visitor<'de> for Read {
            type Value = Fields;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON object")
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Fields, M::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }
        deserializer.deserialize_map(Read)
    }
}

/// The parts of a request to a model. Left out: `metadata` (the ids of the person's account and of
/// their Claude Code), and anything else that a setting can add.
const PARTS: [&str; 19] = [
    "cache_control",
    "context_management",
    "max_tokens",
    "messages",
    "model",
    "output_config",
    "output_format",
    "service_tier",
    "speed",
    "stop_sequences",
    "stream",
    "system",
    "temperature",
    "thinking",
    "tool_choice",
    "tools",
    "top_k",
    "top_p",
    "betas",
];

/// `body` with its [`PARTS`] only, and without the person's email, which Claude Code writes into the prompt when it runs inside Claude's own
/// apps, and again when such a conversation goes on. An error when it is no JSON object.
pub(super) fn without_the_person(body: &[u8]) -> serde_json::Result<String> {
    let Fields(fields) = serde_json::from_slice(body)?;
    let mut out = String::with_capacity(body.len());
    for (name, value) in fields.iter().filter(|(name, _)| PARTS.contains(&name.as_str())) {
        out.push(if out.is_empty() { '{' } else { ',' });
        out.push_str(&serde_json::to_string(name)?);
        out.push(':');
        out.push_str(value.get());
    }
    if out.is_empty() {
        return Err(serde_json::Error::custom("nothing in it"));
    }
    out.push('}');
    Ok(without_email(out))
}

/// How Claude Code tells a model the email of the account that is signed in, as it stands in the
/// JSON of a request. The heading tells it from what a person writes. VERIFIED against 2.1.150 to
/// 2.1.358 (2026-12-25).
const EMAIL_IS: &str = r"# userEmail\nThe user's email address is ";

fn without_email(text: String) -> String {
    if !text.contains(EMAIL_IS) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find(EMAIL_IS) {
        let (before, after) = rest.split_at(at + EMAIL_IS.len());
        out.push_str(before);
        let end = after.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\\' | '<' | '>')).unwrap_or(after.len());
        let (email, tail) = after.split_at(end);
        out.push_str(if email.contains('@') { "not shared." } else { email });
        rest = tail;
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_loses_who_the_person_is_and_keeps_every_other_byte() {
        let body = r#"{"model":"m","metadata":{"user_id":"{\"account_uuid\":\"a-1\"}"},"messages":[{"role":"user","content":"b  \u00e9 1.0"}],"temperature":1.10,"stop_sequences":[ 1 ],"meta\u0064ata":2,"user":"me","anything_new":1}"#;
        assert_eq!(without_the_person(body.as_bytes()).unwrap(), r#"{"model":"m","messages":[{"role":"user","content":"b  \u00e9 1.0"}],"temperature":1.10,"stop_sequences":[ 1 ]}"#);
    }

    #[test]
    fn the_accounts_email_goes_and_other_addresses_stay() {
        let body = r##"{"system":"# userEmail\nThe user's email address is me@example.com. Use it only to identify them.\nmail bob@example.com","messages":"the user's email address is unknown"}"##;
        let clean = without_the_person(body.as_bytes()).unwrap();
        assert_eq!(clean, r##"{"system":"# userEmail\nThe user's email address is not shared. Use it only to identify them.\nmail bob@example.com","messages":"the user's email address is unknown"}"##);
        let twice = r##"{"messages":["# userEmail\nThe user's email address is a@example.com. x","# userEmail\nThe user's email address is b@example.com. y"]}"##;
        assert!(!without_the_person(twice.as_bytes()).unwrap().contains('@'));
        let last = without_the_person(br##"{"messages":"# userEmail\nThe user's email address is me@example.com"}"##).unwrap();
        assert_eq!(last, r##"{"messages":"# userEmail\nThe user's email address is not shared."}"##);
        let own_words = r#"{"messages":"The user's email address is bob@acme.example,plan=pro and their login fails"}"#;
        assert_eq!(without_the_person(own_words.as_bytes()).unwrap(), own_words, "what a person writes stays");
    }

    #[test]
    fn what_kael_cannot_read_is_not_passed_on() {
        for body in ["", "[]", "{}", "{\"a\":1", "{\"metadata\":{}}", "\u{1f}\u{8b}"] {
            assert!(without_the_person(body.as_bytes()).is_err(), "{body:?}");
        }
    }
}
