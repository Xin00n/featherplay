//! Lenient serde field deserialisers matching `serde_json::Value`'s `.as_*()` helpers,
//! skipping unused subtrees in streaming fashion without allocating a DOM.

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use serde::Deserialize;
use serde::de::{
    Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor, value::MapAccessDeserializer,
};

fn drain_seq<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
    while seq.next_element::<IgnoredAny>()?.is_some() {}
    Ok(())
}

fn drain_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
    while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
    Ok(())
}

/// Wrapper that only deserializes `T` from a JSON object, preventing serde's derived
/// `visit_seq` from interpreting a JSON array as positional struct fields.
pub(crate) struct ObjectOnly<T>(pub(crate) T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for ObjectOnly<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = ObjectOnly<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                T::deserialize(MapAccessDeserializer::new(map)).map(ObjectOnly)
            }
        }
        d.deserialize_map(V(PhantomData))
    }
}

/// Returns `true` whenever a JSON key is present, regardless of its value (including `null`).
pub(crate) fn key_present<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    let _ = IgnoredAny::deserialize(d)?;
    Ok(true)
}

/// A JSON value as the lenient readers below take it: a scalar as it is (a string borrowed
/// when it has no escapes), anything else skipped without allocating.
enum Scalar<'de> {
    Bool(bool),
    U64(u64),
    I64(i64),
    F64(f64),
    Str(Cow<'de, str>),
    Other,
}

/// Reads one JSON value as a `Scalar`: one visitor for every lenient scalar field, so serde
/// compiles its value parsing once for them rather than once per kind.
fn scalar<'de, D: Deserializer<'de>>(d: D) -> Result<Scalar<'de>, D::Error> {
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Scalar<'de>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("any JSON value")
        }
        fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
            Ok(Scalar::Bool(v))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
            Ok(Scalar::I64(v))
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
            Ok(Scalar::U64(v))
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> {
            Ok(Scalar::F64(v))
        }
        fn visit_borrowed_str<E: serde::de::Error>(self, v: &'de str) -> Result<Self::Value, E> {
            Ok(Scalar::Str(Cow::Borrowed(v)))
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            Ok(Scalar::Str(Cow::Owned(v.to_owned())))
        }
        fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> {
            Ok(Scalar::Str(Cow::Owned(v)))
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Scalar::Other)
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Scalar::Other)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            drain_seq(seq)?;
            Ok(Scalar::Other)
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            drain_map(map)?;
            Ok(Scalar::Other)
        }
    }
    d.deserialize_any(V)
}

/// JSON string -> `Some(s)`; any other JSON type -> `None`.
pub(crate) fn opt_string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match scalar(d)? {
        Scalar::Str(s) => Some(s.into_owned()),
        _ => None,
    })
}

/// Non-blank trimmed JSON string -> `Some(s)`; blank or non-string -> `None`.
pub(crate) fn opt_trimmed<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(opt_string(d)?.and_then(|s| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_owned())
    }))
}

/// First element of a JSON array if it is a non-blank trimmed string; remaining elements are
/// skipped without allocating.
pub(crate) fn first_trimmed<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    struct Trimmed(Option<String>);
    impl<'de> Deserialize<'de> for Trimmed {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            opt_trimmed(d).map(Trimmed)
        }
    }
    struct V;
    impl<'de> Visitor<'de> for V {
        type Value = Option<String>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional array of strings")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let first = seq.next_element::<Trimmed>()?.and_then(|t| t.0);
            drain_seq(seq)?;
            Ok(first)
        }
        fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            drain_map(map)?;
            Ok(None)
        }
    }
    d.deserialize_any(V)
}

/// JSON bool -> `Some(b)`; any other JSON type -> `None`.
pub(crate) fn opt_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(match scalar(d)? {
        Scalar::Bool(v) => Some(v),
        _ => None,
    })
}

/// JSON non-negative integer -> `Some(u64)`; any other JSON type -> `None`.
pub(crate) fn opt_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(match scalar(d)? {
        Scalar::U64(v) => Some(v),
        Scalar::I64(v) => u64::try_from(v).ok(),
        _ => None,
    })
}

/// JSON non-negative integer or numeric string -> `Some(u64)`; anything else -> `None`.
pub(crate) fn opt_u64_or_str<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(match scalar(d)? {
        Scalar::U64(v) => Some(v),
        Scalar::I64(v) => u64::try_from(v).ok(),
        Scalar::Str(s) => s.parse().ok(),
        _ => None,
    })
}

/// JSON number -> `Some(f64)`; any other JSON type -> `None`.
pub(crate) fn opt_f64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    Ok(match scalar(d)? {
        Scalar::F64(v) => Some(v),
        Scalar::U64(v) => Some(v as f64),
        Scalar::I64(v) => Some(v as f64),
        _ => None,
    })
}

/// JSON object -> `Some(T)`; any non-object value -> `None`.
pub(crate) fn opt_map<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    struct V<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
        type Value = Option<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional object")
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            T::deserialize(MapAccessDeserializer::new(map)).map(Some)
        }
        fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(None)
        }
        fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
            drain_seq(seq)?;
            Ok(None)
        }
    }
    d.deserialize_any(V(PhantomData))
}

/// JSON array of objects -> `Vec<T>` (non-object elements ignored); non-array -> empty `Vec`.
pub(crate) fn vec_of_maps<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<T>, D::Error> {
    struct Item<T>(Option<T>);
    impl<'de, T: Deserialize<'de>> Deserialize<'de> for Item<T> {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            opt_map(d).map(Item)
        }
    }
    struct V<T>(PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an optional array of objects")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(Item(item)) = seq.next_element::<Item<T>>()? {
                if let Some(item) = item {
                    out.push(item);
                }
            }
            Ok(out)
        }
        fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
            Ok(Vec::new())
        }
        fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
            drain_map(map)?;
            Ok(Vec::new())
        }
    }
    d.deserialize_any(V(PhantomData))
}

#[cfg(test)]
pub(crate) mod test_support {
    use proptest::prelude::*;
    use serde::ser::SerializeMap;
    use serde::{Serialize, Serializer};
    use serde_json::{Map, Number, Value};

    /// Serialises `(key, value)` pairs as a JSON object in the exact order given (unlike
    /// `serde_json::Map`, which sorts keys alphabetically).
    pub(crate) fn serialize_entries(entries: &[(String, Value)]) -> String {
        struct Ordered<'a>(&'a [(String, Value)]);
        impl Serialize for Ordered<'_> {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                let mut map = s.serialize_map(Some(self.0.len()))?;
                for (k, v) in self.0 {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
        serde_json::to_string(&Ordered(entries)).expect("serializing JSON entries cannot fail")
    }

    /// Deterministically permutes `items` using proptest-generated swap indices.
    pub(crate) fn permute<T>(mut items: Vec<T>, swaps: &[u8]) -> Vec<T> {
        let len = items.len();
        if len > 1 {
            for (i, &s) in swaps.iter().enumerate() {
                let a = i % len;
                let b = usize::from(s) % len;
                items.swap(a, b);
            }
        }
        items
    }

    pub(crate) fn arb_finite_f64() -> BoxedStrategy<f64> {
        prop_oneof![
            Just(0.0_f64),
            Just(-0.0_f64),
            Just(1.0_f64),
            Just(-1.5_f64),
            Just(1e20_f64),
            Just(1e300_f64),
            Just(-1e300_f64),
            Just(f64::MAX),
            Just(f64::MIN),
            Just(f64::MIN_POSITIVE),
            prop::num::f64::NORMAL | prop::num::f64::SUBNORMAL | prop::num::f64::ZERO,
        ]
        .boxed()
    }

    pub(crate) fn arb_unicode_string() -> BoxedStrategy<String> {
        prop::collection::vec(any::<char>(), 0..24)
            .prop_map(|cs| cs.into_iter().collect())
            .boxed()
    }

    pub(crate) fn arb_tricky_string() -> BoxedStrategy<String> {
        prop_oneof![
            Just(String::new()),
            Just("   \t\n\r".into()),
            Just("\u{00A0}\u{2003}\u{3000}".into()),
            Just("0".into()),
            Just("42".into()),
            Just(u64::MAX.to_string()),
            Just("18446744073709551616".into()),
            Just("-1".into()),
            Just(" 42 ".into()),
            Just("+42".into()),
            Just("1.5".into()),
            Just("\"quoted\"\\slash\nline\0nul".into()),
            any::<u64>().prop_map(|n| n.to_string()),
            (
                arb_unicode_string(),
                prop::sample::select(vec!["", " ", "  \t\n", "\u{00A0}"])
            )
                .prop_map(|(s, pad)| format!("{pad}{s}{pad}")),
            arb_unicode_string(),
        ]
        .boxed()
    }

    fn arb_key() -> BoxedStrategy<String> {
        prop_oneof![
            Just("a".into()),
            Just("b".into()),
            Just("k".into()),
            Just("extra".into()),
            arb_unicode_string(),
        ]
        .boxed()
    }

    /// Arbitrary `serde_json::Value` tree covering null, bool, u64/i64/finite f64,
    /// Unicode/escaped/numeric/whitespace strings, and nested arrays/objects.
    pub(crate) fn arb_json_value() -> BoxedStrategy<Value> {
        let leaf = prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::Bool),
            any::<u64>().prop_map(|n| Value::Number(n.into())),
            any::<i64>().prop_map(|n| Value::Number(n.into())),
            arb_finite_f64().prop_map(|f| {
                Number::from_f64(f).map_or_else(|| Value::Number(0.into()), Value::Number)
            }),
            arb_tricky_string().prop_map(Value::String),
        ];
        leaf.prop_recursive(4, 48, 6, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
                prop::collection::vec((arb_key(), inner), 0..6).prop_map(|pairs| {
                    let map: Map<String, Value> = pairs.into_iter().collect();
                    Value::Object(map)
                }),
            ]
        })
        .boxed()
    }

    /// Generates extra unknown `(key, value)` entries whose keys are guaranteed not to collide
    /// with `forbidden` and have no duplicates among themselves.
    pub(crate) fn arb_extra_entries(
        forbidden: &'static [&'static str],
        max_len: usize,
    ) -> BoxedStrategy<Vec<(String, Value)>> {
        prop::collection::vec((arb_unicode_string(), arb_json_value()), 0..=max_len)
            .prop_map(move |pairs| {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::with_capacity(pairs.len());
                for (raw_k, v) in pairs {
                    let k = if forbidden.contains(&raw_k.as_str()) {
                        format!("__extra_{raw_k}")
                    } else {
                        raw_k
                    };
                    if seen.insert(k.clone()) {
                        out.push((k, v));
                    }
                }
                out
            })
            .boxed()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde::Deserialize;
    use serde_json::Value;

    use super::test_support::{arb_extra_entries, arb_json_value, permute, serialize_entries};
    use super::*;

    #[derive(Debug, Default, PartialEq, Deserialize)]
    #[serde(default)]
    struct SampleMap {
        #[serde(deserialize_with = "opt_string")]
        a: Option<String>,
        #[serde(deserialize_with = "opt_u64")]
        b: Option<u64>,
        #[serde(rename = "k", deserialize_with = "key_present")]
        has_k: bool,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct AllHelpers {
        #[serde(deserialize_with = "opt_string")]
        s: Option<String>,
        #[serde(deserialize_with = "opt_trimmed")]
        t: Option<String>,
        #[serde(deserialize_with = "first_trimmed")]
        ft: Option<String>,
        #[serde(deserialize_with = "opt_bool")]
        b: Option<bool>,
        #[serde(deserialize_with = "opt_u64")]
        u: Option<u64>,
        #[serde(deserialize_with = "opt_u64_or_str")]
        us: Option<u64>,
        #[serde(deserialize_with = "opt_f64")]
        f: Option<f64>,
        #[serde(rename = "k", deserialize_with = "key_present")]
        has_k: bool,
        #[serde(deserialize_with = "opt_map")]
        m: Option<SampleMap>,
        #[serde(deserialize_with = "vec_of_maps")]
        vm: Vec<SampleMap>,
        #[serde(deserialize_with = "opt_u64")]
        sentinel: Option<u64>,
    }

    fn oracle_sample_map(v: &Value) -> Option<SampleMap> {
        let obj = v.as_object()?;
        Some(SampleMap {
            a: obj.get("a").and_then(Value::as_str).map(str::to_owned),
            b: obj.get("b").and_then(Value::as_u64),
            has_k: obj.contains_key("k"),
        })
    }

    fn oracle_opt_trimmed(v: &Value) -> Option<String> {
        v.as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }

    fn oracle_first_trimmed(v: &Value) -> Option<String> {
        v.as_array()
            .and_then(|arr| arr.first())
            .and_then(oracle_opt_trimmed)
    }

    fn oracle_u64_or_str(v: &Value) -> Option<u64> {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
    }

    fn oracle_vec_of_maps(v: &Value) -> Vec<SampleMap> {
        match v.as_array() {
            Some(arr) => arr.iter().filter_map(oracle_sample_map).collect(),
            None => Vec::new(),
        }
    }

    proptest! {
        /// Every streaming helper in `lenient` matches `serde_json::Value`'s `.as_*()` oracle
        /// on arbitrary JSON values, even when surrounded by unknown keys in arbitrary order
        /// and followed by a sentinel field verifying clean stream draining.
        #[test]
        fn every_helper_matches_value_oracle(
            val in arb_json_value(),
            include_k in any::<bool>(),
            k_val in arb_json_value(),
            extra in arb_extra_entries(&["s", "t", "ft", "b", "u", "us", "f", "k", "m", "vm", "sentinel"], 6),
            swaps in prop::collection::vec(any::<u8>(), 0..32),
            sentinel_val in any::<u64>(),
        ) {
            let mut entries = extra;
            for key in ["s", "t", "ft", "b", "u", "us", "f", "m", "vm"] {
                entries.push((key.to_owned(), val.clone()));
            }
            if include_k {
                entries.push(("k".to_owned(), k_val));
            }
            entries.push(("sentinel".to_owned(), Value::Number(sentinel_val.into())));
            let ordered = permute(entries, &swaps);
            let json = serialize_entries(&ordered);

            let parsed: AllHelpers = serde_json::from_str(&json).expect("valid JSON must parse");
            let dom: Value = serde_json::from_str(&json).expect("valid JSON must parse as Value");
            let obj = dom.as_object().expect("top-level object");
            let ref_val = obj.get("s").expect("field present");

            prop_assert_eq!(parsed.s, ref_val.as_str().map(str::to_owned));
            prop_assert_eq!(parsed.t, oracle_opt_trimmed(ref_val));
            prop_assert_eq!(parsed.ft, oracle_first_trimmed(ref_val));
            prop_assert_eq!(parsed.b, ref_val.as_bool());
            prop_assert_eq!(parsed.u, ref_val.as_u64());
            prop_assert_eq!(parsed.us, oracle_u64_or_str(ref_val));
            prop_assert_eq!(
                parsed.f.map(f64::to_bits),
                ref_val.as_f64().map(f64::to_bits)
            );
            prop_assert_eq!(parsed.has_k, obj.contains_key("k"));
            prop_assert_eq!(parsed.m, oracle_sample_map(ref_val));
            prop_assert_eq!(parsed.vm, oracle_vec_of_maps(ref_val));
            prop_assert_eq!(parsed.sentinel, Some(sentinel_val));
        }

        /// Escaped JSON strings (which `serde_json` delivers via `visit_string` rather than
        /// borrowed `visit_str`) match the `serde_json::Value` oracle across every helper,
        /// including `opt_u64_or_str` parsing escaped ASCII digits like `\u0034\u0032`.
        #[test]
        fn unicode_escaped_strings_match_oracle(
            digits in any::<u64>(),
            prefix_ws in prop::sample::select(vec!["", "\\u0020", "\\t\\n"]),
            text in prop::collection::vec(prop::char::range(' ', '~'), 0..16),
            tail in prop::collection::vec(arb_json_value(), 0..4),
        ) {
            let escaped_digits: String = digits
                .to_string()
                .bytes()
                .map(|b| format!("\\u{b:04x}"))
                .collect();
            let raw_text: String = text.into_iter().collect();
            let escaped_text = serde_json::to_string(&raw_text).unwrap();
            let escaped_text_inner = &escaped_text[1..escaped_text.len() - 1];
            let tail_json: Vec<String> = tail
                .iter()
                .map(|v| serde_json::to_string(v).unwrap())
                .collect();
            let ft_array = if tail_json.is_empty() {
                format!("[\"{prefix_ws}{escaped_text_inner}{prefix_ws}\"]")
            } else {
                format!(
                    "[\"{prefix_ws}{escaped_text_inner}{prefix_ws}\",{}]",
                    tail_json.join(",")
                )
            };
            let json = format!(
                "{{\"s\":\"{prefix_ws}{escaped_text_inner}\",\
                  \"t\":\"{prefix_ws}{escaped_text_inner}{prefix_ws}\",\
                  \"ft\":{ft_array},\
                  \"b\":\"{escaped_digits}\",\
                  \"u\":\"{escaped_digits}\",\
                  \"us\":\"{escaped_digits}\",\
                  \"f\":\"{escaped_digits}\",\
                  \"m\":\"{escaped_digits}\",\
                  \"vm\":\"{escaped_digits}\",\
                  \"sentinel\":77}}"
            );

            let parsed: AllHelpers = serde_json::from_str(&json).expect("valid escaped JSON");
            let dom: Value = serde_json::from_str(&json).expect("valid escaped JSON DOM");
            let obj = dom.as_object().unwrap();

            prop_assert_eq!(parsed.s, obj["s"].as_str().map(str::to_owned));
            prop_assert_eq!(parsed.t, oracle_opt_trimmed(&obj["t"]));
            prop_assert_eq!(parsed.ft, oracle_first_trimmed(&obj["ft"]));
            prop_assert_eq!(parsed.b, None);
            prop_assert_eq!(parsed.u, None);
            prop_assert_eq!(parsed.us, Some(digits));
            prop_assert_eq!(parsed.f, None);
            prop_assert_eq!(parsed.m, None);
            prop_assert!(parsed.vm.is_empty());
            prop_assert_eq!(parsed.sentinel, Some(77));
        }
    }
}
