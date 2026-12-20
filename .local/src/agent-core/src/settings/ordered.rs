//! A JSON document that keeps its file's key order, for `json-overlay`: serde_json's map sorts its
//! keys (its `preserve_order` feature would change every other output of the build), and
//! fleet-dispatch's `workers` ranks by the order the conf file lists them in.

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use serde_json::Value;
use std::fmt;

/// A scalar as serde_json holds it, an array, or an object as its (key, value) pairs in file order.
#[derive(Debug, PartialEq)]
pub enum Doc {
    Leaf(Value),
    Arr(Vec<Doc>),
    Obj(Vec<(String, Doc)>),
}

impl Doc {
    /// Set `v` at path `q` (an object key as a string, an array index as a number), as jq's
    /// setpath does: a new last key goes at the end of its object; a path whose step before the
    /// last is missing, or an index past the end, changes nothing.
    pub fn set(&mut self, q: &[Value], v: &Value) {
        let Some((k, rest)) = q.split_first() else {
            *self = Doc::from(v);
            return;
        };
        match (self, k) {
            (Doc::Obj(pairs), Value::String(n)) => match pairs.iter_mut().find(|(p, _)| p == n) {
                Some((_, d)) => d.set(rest, v),
                None if rest.is_empty() => pairs.push((n.clone(), Doc::from(v))),
                None => {}
            },
            (Doc::Arr(items), Value::Number(i)) => {
                if let Some(d) = i.as_u64().and_then(|i| items.get_mut(i as usize)) {
                    d.set(rest, v);
                }
            }
            _ => {}
        }
    }
}

impl From<&Value> for Doc {
    fn from(v: &Value) -> Doc {
        match v {
            Value::Array(a) => Doc::Arr(a.iter().map(Doc::from).collect()),
            Value::Object(o) => {
                Doc::Obj(o.iter().map(|(k, v)| (k.clone(), Doc::from(v))).collect())
            }
            v => Doc::Leaf(v.clone()),
        }
    }
}

impl Serialize for Doc {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Doc::Leaf(v) => v.serialize(s),
            Doc::Arr(items) => {
                let mut seq = s.serialize_seq(Some(items.len()))?;
                for d in items {
                    seq.serialize_element(d)?;
                }
                seq.end()
            }
            Doc::Obj(pairs) => {
                let mut map = s.serialize_map(Some(pairs.len()))?;
                for (k, d) in pairs {
                    map.serialize_entry(k, d)?;
                }
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for Doc {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Doc, D::Error> {
        d.deserialize_any(DocVisitor)
    }
}

struct DocVisitor;

impl<'de> Visitor<'de> for DocVisitor {
    type Value = Doc;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("any JSON value")
    }
    fn visit_bool<E>(self, b: bool) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(b)))
    }
    fn visit_i64<E>(self, n: i64) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(n)))
    }
    fn visit_u64<E>(self, n: u64) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(n)))
    }
    fn visit_f64<E>(self, n: f64) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(n)))
    }
    fn visit_str<E>(self, t: &str) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(t)))
    }
    fn visit_string<E>(self, t: String) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::from(t)))
    }
    fn visit_unit<E>(self) -> Result<Doc, E> {
        Ok(Doc::Leaf(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Doc, A::Error> {
        let mut items = Vec::new();
        while let Some(d) = seq.next_element()? {
            items.push(d);
        }
        Ok(Doc::Arr(items))
    }
    // a repeated key keeps its first place and its last value, as jq reads one
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Doc, A::Error> {
        let mut pairs: Vec<(String, Doc)> = Vec::new();
        while let Some((k, d)) = map.next_entry::<String, Doc>()? {
            match pairs.iter_mut().find(|(p, _)| *p == k) {
                Some(slot) => slot.1 = d,
                None => pairs.push((k, d)),
            }
        }
        Ok(Doc::Obj(pairs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(t: &str) -> Doc {
        serde_json::from_str(t).unwrap()
    }

    #[test]
    fn keeps_file_order_through_a_set() {
        let mut d = doc(r#"{"z":{"b":1,"a":2},"y":[{"name":"x","n":1}],"a":true}"#);
        d.set(&[json!("z"), json!("a")], &json!(5));
        d.set(&[json!("y"), json!(0), json!("n")], &json!("two"));
        d.set(&[json!("z"), json!("new")], &json!(false));
        assert_eq!(
            serde_json::to_string(&d).unwrap(),
            r#"{"z":{"b":1,"a":5,"new":false},"y":[{"name":"x","n":"two"}],"a":true}"#
        );
    }

    #[test]
    fn a_missing_step_or_index_changes_nothing() {
        let mut d = doc(r#"{"a":[1]}"#);
        d.set(&[json!("b"), json!("c")], &json!(1));
        d.set(&[json!("a"), json!(3)], &json!(1));
        assert_eq!(serde_json::to_string(&d).unwrap(), r#"{"a":[1]}"#);
    }

    #[test]
    fn a_repeated_key_keeps_its_place_and_last_value() {
        assert_eq!(
            serde_json::to_string(&doc(r#"{"a":1,"b":2,"a":3}"#)).unwrap(),
            r#"{"a":3,"b":2}"#
        );
    }
}
