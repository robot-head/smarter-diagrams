//! Share one JSON reader across the browser's options, gestures, edits
//! and Base16 palettes. Decode the resulting tree by reference so that
//! each typed input needs no separate streaming parser.
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

#[cfg(feature = "wasm")]
pub(crate) fn parse<T: serde::de::DeserializeOwned>(json: &str) -> Result<T, serde_json::Error> {
    let value = read(json, true)?;
    T::deserialize(&value)
}

// A Base16 scheme has the same map semantics as serde_json::Value.
// Typed controls instead reject duplicate keys, including inside a
// coordinate, before a map insertion can overwrite the original value.
pub(crate) fn value(json: &str) -> Result<Value, serde_json::Error> {
    read(json, false)
}

fn read(json: &str, reject_duplicates: bool) -> Result<Value, serde_json::Error> {
    let mut de = serde_json::Deserializer::from_str(json);
    let value = Reader { reject_duplicates }.deserialize(&mut de)?;
    de.end()?;
    Ok(value)
}

#[derive(Copy, Clone)]
struct Reader {
    reject_duplicates: bool,
}

impl<'de> DeserializeSeed<'de> for Reader {
    type Value = Value;
    fn deserialize<D: Deserializer<'de>>(self, de: D) -> Result<Value, D::Error> {
        de.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Reader {
    type Value = Value;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }
    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut items = Vec::new();
        while let Some(value) = a.next_element_seed(self)? {
            items.push(value);
        }
        Ok(Value::Array(items))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Value, A::Error> {
        let mut object = serde_json::Map::new();
        while let Some(key) = a.next_key()? {
            let value = a.next_value_seed(self)?;
            if object.insert(key, value).is_some() && self.reject_duplicates {
                return Err(A::Error::custom("duplicate field"));
            }
        }
        Ok(Value::Object(object))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn palette_maps_keep_the_same_semantics_as_json_values() {
        let json =
            r#"{"base00":"000","base\u0030\u0030":"222","extra":[null,false,{"k":-1,"k":2.5}]}"#;
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        assert_eq!(super::value(json).unwrap(), v);
        assert!(super::value("{}[]").is_err());
    }

    #[cfg(feature = "wasm")]
    #[test]
    fn typed_browser_inputs_keep_their_values_and_validation() {
        use super::parse;
        use crate::{
            LayoutOptions,
            edit::{DiagramEditOp, Drag},
        };
        let options = r#"{"grid":12.5,"variant":null,"shape_budget":0,"explore_candidates":false}"#;
        let a = parse::<LayoutOptions>(options).unwrap();
        let b: LayoutOptions = serde_json::from_str(options).unwrap();
        assert_eq!(
            serde_json::to_value(a).unwrap(),
            serde_json::to_value(b).unwrap()
        );
        let edits = r#"[{"MoveLabel":{"edge":"a->b","position":{"x":-9,"y":2.5}}},{"ResetLabel":{"edge":"a->b"}}]"#;
        assert_eq!(
            parse::<Vec<DiagramEditOp>>(edits).unwrap(),
            serde_json::from_str::<Vec<DiagramEditOp>>(edits).unwrap()
        );
        let drags = r#"[{"node":"α\u0020→β","position":{"x":-0.25,"y":1e2}}]"#;
        assert_eq!(
            parse::<Vec<Drag>>(drags).unwrap(),
            serde_json::from_str::<Vec<Drag>>(drags).unwrap()
        );
        assert!(parse::<LayoutOptions>(r#"{"grid":0,"grid":16}"#).is_err());
        assert!(parse::<LayoutOptions>(r#"{"shape_budget":-1}"#).is_err());
        assert!(
            parse::<Vec<Drag>>(r#"[{"node":"a","position":{"x":1,"\u0078":0,"y":2}}]"#).is_err()
        );
        assert!(
            parse::<Vec<DiagramEditOp>>(r#"[{"ResetLabel":{"edge":"a->b","other":0}}]"#).is_err()
        );
        assert!(parse::<Vec<DiagramEditOp>>(r#"[]{}"#).is_err());
    }
}
