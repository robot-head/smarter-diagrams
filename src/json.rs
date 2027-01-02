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

#[cfg(feature = "wasm")]
pub(crate) fn options(json: &str) -> Result<crate::LayoutOptions, serde_json::Error> {
    use crate::{LayoutOptions, solver::Weights};
    // A viewport can be absent or null. When it is supplied, both
    // dimensions are required in either the named or positional form.
    fn viewport_from(v: &Value) -> Result<Option<crate::Viewport>, serde_json::Error> {
        use serde::Deserialize;
        let (w, h) = match v {
            Value::Null => return Ok(None),
            Value::Array(a) if a.len() == 2 => (&a[0], &a[1]),
            Value::Object(_) => (&v["width"], &v["height"]),
            _ => {
                return Err(serde_json::Error::custom(
                    "expected a viewport with width and height",
                ));
            }
        };
        Ok(Some(crate::Viewport {
            width: f64::deserialize(w)?,
            height: f64::deserialize(h)?,
        }))
    }
    // Share map/sequence handling across both settings types. A separate
    // generated visitor for each positional and named form is costly in Wasm.
    // Exhaustive destructuring makes adding a field a compile-time check.
    macro_rules! set {
        (viewport, $item:expr, $target:expr) => {
            *$target = viewport_from($item)?
        };
        (weights, $item:expr, $target:expr) => {
            *$target = weights_from($item)?
        };
        ($name:ident, $item:expr, $target:expr) => {
            *$target = serde::Deserialize::deserialize($item)?
        };
    }
    macro_rules! settings {
        ($input:expr, $ty:ident { $($field:ident),+ $(,)? }) => {{
            let value = $input;
            let mut result = $ty::default();
            let $ty { $($field),+ } = &mut result;
            let mut items = match value {
                Value::Array(a) => a.iter(),
                Value::Object(_) => [].iter(),
                _ => return Err(serde_json::Error::custom("expected a settings object")),
            };
            $(if let Some(item) = items.next().or_else(|| value.get(stringify!($field))) {
                set!($field, item, $field);
            })+
            if items.next().is_some() { return Err(serde_json::Error::custom("too many settings")); }
            Ok(result)
        }};
    }
    fn weights_from(v: &Value) -> Result<Weights, serde_json::Error> {
        settings!(
            v,
            Weights {
                pin,
                crossing,
                flip,
                bend,
                pill,
                backward,
                length,
                centeredness,
                source_order,
                symmetry
            }
        )
    }
    settings!(
        &read(json, true)?,
        LayoutOptions {
            grid,
            margin,
            stub,
            port_spacing,
            corner,
            lane_spacing,
            container_padding,
            weights,
            variant,
            polish_steps,
            shape_budget,
            max_layer_width,
            target_aspect_ratio,
            explore_candidates,
            viewport
        }
    )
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
    fn browser_settings_match_native_defaults_order_and_validation() {
        use crate::LayoutOptions;
        for input in [
            "{}",
            "[]",
            r#"{"viewport":null}"#,
            r#"{"viewport":{"height":800,"width":1280,"dpr":2}}"#,
            r#"{"viewport":{"width":360,"height":640},"weights":{"pin":5,"length":3.25},"unknown":1}"#,
            r#"{"grid":8,"margin":6,"stub":12,"port_spacing":8,"corner":3,"lane_spacing":20,"container_padding":9,"weights":{"pin":1,"crossing":2,"flip":3,"bend":4,"pill":5,"backward":6,"length":7,"centeredness":8,"source_order":9,"symmetry":10},"variant":"v1","polish_steps":3,"shape_budget":5,"max_layer_width":10,"target_aspect_ratio":2.5,"explore_candidates":false,"viewport":null}"#,
            // The last field on an older positional input is still a boolean.
            r#"[8,6,12,8,3,20,9,[1,2,3,4,5,6,7,8,9,10],"v1",3,5,10,2.5,false]"#,
            r#"[8,6,12,8,3,20,9,[1,2],null,3,5,10,2.5,true,[360,640]]"#,
        ] {
            let expected = serde_json::from_str::<LayoutOptions>(input).unwrap();
            let actual = super::options(input).unwrap();
            assert_eq!(
                serde_json::to_value(actual).unwrap(),
                serde_json::to_value(expected).unwrap(),
                "{input}"
            );
        }
        for input in [
            "null",
            "{}[]",
            r#"{"weights":null}"#,
            r#"{"weights":{"length":"hi"}}"#,
            r#"{"grid":8,"grid":10}"#,
            r#"{"viewport":{"width":5}}"#,
            r#"{"viewport":[360]}"#,
            r#"{"viewport":[360,640,2]}"#,
            r#"{"viewport":{"height":true,"width":360}}"#,
            r#"{"viewport":{"width":5,"height":6,"he\u0069ght":10}}"#,
            r#"{"weights":[1,2,3,4,5,6,7,8,9,10,11]}"#,
            r#"[8,6,12,8,3,20,9,[],null,3,5,10,2.5,true,null,0]"#,
            r#"{"shape_budget":-1}"#,
        ] {
            assert!(super::options(input).is_err(), "{input}");
        }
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
