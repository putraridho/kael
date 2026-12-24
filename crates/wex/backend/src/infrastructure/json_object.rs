//! A JSON object read into a borrowed struct, and only an object.
//!
//! A derived `Deserialize` also takes a struct from a JSON array (its fields in order), which
//! reading the same line as a `Value` and indexing it by key never does. The borrowed fast
//! paths over streamed deltas wrap each struct in [`Object`], so they accept only lines whose
//! `Value` reads the same, and every other line falls back to the `Value` read.

use std::fmt;
use std::marker::PhantomData;

use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};

/// `T`, read from a JSON object and nothing else.
pub(crate) struct Object<T>(pub T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Object<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct OnlyAnObject<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for OnlyAnObject<T> {
            type Value = Object<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Object<T>, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(Object)
            }
        }
        deserializer.deserialize_map(OnlyAnObject(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Deserialize, Debug, PartialEq)]
    struct Pair<'a> {
        a: &'a str,
        b: Option<u8>,
    }

    #[test]
    fn reads_an_object_but_not_an_array() {
        let read = |s| serde_json::from_str::<Object<Pair>>(s).ok().map(|o| o.0);
        assert_eq!(read(r#"{"a":"x","b":1,"c":[1]}"#), Some(Pair { a: "x", b: Some(1) }));
        assert_eq!(read(r#"{"a":"x"}"#), Some(Pair { a: "x", b: None }));
        assert_eq!(serde_json::from_str::<Pair>(r#"["x",1]"#).ok(), Some(Pair { a: "x", b: Some(1) }));
        assert_eq!(read(r#"["x",1]"#), None);
        assert_eq!(read(r#"{"a":"x","a":"y"}"#), None);
        assert_eq!(read(r#"{"a":"\"x\""}"#), None, "an escaped string cannot be borrowed");
    }
}
