//! The data folder's JSON as Cra writes it: Foundation's `JSONEncoder` with `.prettyPrinted`,
//! `.sortedKeys` and `.iso8601` dates. Ids are upper-case UUIDs, dates are whole seconds in UTC,
//! a dictionary keyed by UUID is a flat `[key, value, key, value]` array, and `Data` is base64.
//! Writing the same bytes Cra writes keeps a data folder readable by both apps.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use chrono::{DateTime, SecondsFormat, SubsecRound, Utc};
use serde::de::{self, Deserializer, SeqAccess, Visitor};
use serde::ser::{SerializeSeq, Serializer};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// An id as Foundation's `UUID` codes it: upper case on the way out, any case on the way in.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Id(pub uuid::Uuid);

impl Id {
    /// The all-zero id (Cra's `sharedFavoritesSpaceID`, and the ids its recordings zero out).
    pub const NIL: Id = Id(uuid::Uuid::nil());

    pub fn new() -> Id {
        Id(uuid::Uuid::new_v4())
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0.hyphenated().encode_upper(&mut uuid::Uuid::encode_buffer()))
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Id {
    type Err = uuid::Error;
    /// Only the hyphenated form, as `UUID(uuidString:)` takes it.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() != 36 {
            return Err(uuid::Uuid::parse_str("").unwrap_err());
        }
        uuid::Uuid::parse_str(s).map(Id)
    }
}

impl Serialize for Id {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Id {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(|_| de::Error::custom(format!("invalid UUID string: {s}")))
    }
}

/// A date as `.iso8601` codes it: `2026-10-01T08:00:00Z`. Foundation drops the fraction of a
/// second when it writes, so a time here never carries one.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(DateTime<Utc>);

impl Timestamp {
    pub fn now() -> Timestamp {
        Timestamp::from(Utc::now())
    }

    pub fn as_datetime(&self) -> DateTime<Utc> {
        self.0
    }

    pub fn seconds_since(&self, earlier: Timestamp) -> i64 {
        (self.0 - earlier.0).num_seconds()
    }
}

impl From<DateTime<Utc>> for Timestamp {
    fn from(d: DateTime<Utc>) -> Self {
        Timestamp(d.trunc_subsecs(0))
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.to_rfc3339_opts(SecondsFormat::Secs, true))
    }
}

impl fmt::Debug for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl FromStr for Timestamp {
    type Err = chrono::ParseError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        DateTime::parse_from_rfc3339(s).map(|d| Timestamp::from(d.with_timezone(&Utc)))
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        s.parse().map_err(|_| de::Error::custom(format!("Expected date string to be ISO8601-formatted: {s}")))
    }
}

/// A dictionary keyed by UUID as Foundation codes it, since its keys aren't strings:
/// `[k1, v1, k2, v2]`. Works for any value: `[UUID: Double]`, `[UUID: UUID]`, `[UUID: [Date]]`.
pub mod id_map {
    use std::marker::PhantomData;

    use super::*;

    pub fn serialize<V: Serialize, S: Serializer>(map: &BTreeMap<Id, V>, s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(map.len() * 2))?;
        for (k, v) in map {
            seq.serialize_element(k)?;
            seq.serialize_element(v)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, V: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<BTreeMap<Id, V>, D::Error> {
        struct Pairs<V>(PhantomData<V>);
        impl<'de, V: Deserialize<'de>> Visitor<'de> for Pairs<V> {
            type Value = BTreeMap<Id, V>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an array of alternating UUID keys and values")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut out = BTreeMap::new();
                while let Some(k) = seq.next_element::<Id>()? {
                    let v = seq
                        .next_element::<V>()?
                        .ok_or_else(|| de::Error::custom("Expected key/value pairs, found an odd number of elements"))?;
                    out.insert(k, v);
                }
                Ok(out)
            }
        }
        d.deserialize_seq(Pairs(PhantomData))
    }

    /// The same map as a value of its own, for reading it leniently or inside an Option.
    #[derive(Clone, Debug, Default, PartialEq)]
    pub struct IdMap<V>(pub BTreeMap<Id, V>);

    impl<V: Serialize> Serialize for IdMap<V> {
        fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            serialize(&self.0, s)
        }
    }

    impl<'de, V: Deserialize<'de>> Deserialize<'de> for IdMap<V> {
        fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            deserialize(d).map(IdMap)
        }
    }
}

/// `Data` as Foundation codes it: a base64 string.
pub mod base64_data {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    use super::*;

    pub fn serialize<S: Serializer>(data: &Option<Vec<u8>>, s: S) -> Result<S::Ok, S::Error> {
        match data {
            Some(bytes) => s.serialize_str(&STANDARD.encode(bytes)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Vec<u8>>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| STANDARD.decode(s).map_err(de::Error::custom))
            .transpose()
    }
}

/// Reads `value` as `T`, or nothing when it is missing or doesn't fit: Cra's `try? decodeIfPresent`,
/// for keys a newer app may write in a shape this one doesn't know.
pub fn lenient<T: serde::de::DeserializeOwned>(value: Option<Value>) -> Option<T> {
    value.and_then(|v| serde_json::from_value(v).ok())
}

/// A JSON object read key by key the way Foundation's keyed container reads it.
pub(crate) struct Keys<'a>(pub(crate) &'a serde_json::Map<String, Value>);

impl Keys<'_> {
    /// The key is there, whatever its value (`container.contains`).
    pub(crate) fn has(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// `decodeIfPresent`: missing or null is None, a value of the wrong type is an error.
    pub(crate) fn strict<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<Option<T>, String> {
        match self.0.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| format!("{key}: {e}")),
        }
    }

    /// `decode`: the key must be there.
    pub(crate) fn required<T: serde::de::DeserializeOwned>(&self, key: &str) -> Result<T, String> {
        self.strict(key)?.ok_or_else(|| format!("No value associated with key \"{key}\""))
    }

    /// `try? decodeIfPresent`: anything that doesn't read is None.
    pub(crate) fn lenient<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.strict(key).ok().flatten()
    }
}

/// Encodes `value` the way Cra's `JSONStore` does, byte for byte: two-space indent, `"key" : value`,
/// keys sorted, `/` escaped as `\/`, empty containers as an open line, no newline at the end.
pub fn to_cra_json<T: Serialize>(value: &T) -> serde_json::Result<String> {
    let v = serde_json::to_value(value)?;
    let mut out = String::new();
    write_value(&mut out, &v, 0);
    Ok(out)
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("  ");
    }
}

fn write_value(out: &mut String, v: &Value, level: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => write_number(out, n),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            out.push_str(if items.is_empty() { "[\n\n" } else { "[\n" });
            for (i, item) in items.iter().enumerate() {
                indent(out, level + 1);
                write_value(out, item, level + 1);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, level);
            out.push(']');
        }
        Value::Object(map) => {
            out.push_str(if map.is_empty() { "{\n\n" } else { "{\n" });
            // serde_json's Map is a BTreeMap without `preserve_order`; sort anyway so it never depends on that.
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for (i, k) in keys.iter().enumerate() {
                indent(out, level + 1);
                write_string(out, k);
                out.push_str(" : ");
                write_value(out, &map[*k], level + 1);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            indent(out, level);
            out.push('}');
        }
    }
}

fn write_number(out: &mut String, n: &serde_json::Number) {
    if let Some(f) = n.as_f64().filter(|_| n.is_f64()) {
        // Foundation writes a whole Double without a fraction: 1, not 1.0.
        if f.fract() == 0.0 && f.abs() < 1e15 {
            out.push_str(&format!("{}", f as i64));
        } else {
            out.push_str(&format!("{f}"));
        }
    } else {
        out.push_str(&n.to_string());
    }
}

fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '/' => out.push_str("\\/"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_upper_case_and_read_in_any_case() {
        let id: Id = "d0000000-0000-0000-0000-00000000000a".parse().unwrap();
        assert_eq!(id.to_string(), "D0000000-0000-0000-0000-00000000000A");
        assert!("D00000000000000000000000000000000".parse::<Id>().is_err());
    }

    #[test]
    fn dates_are_whole_seconds_in_utc() {
        let t: Timestamp = "2026-10-01T10:00:00.750+02:00".parse().unwrap();
        assert_eq!(t.to_string(), "2026-10-01T08:00:00Z");
    }

    #[test]
    fn writes_like_foundation() {
        let v = serde_json::json!({"b": [], "a": {"url": "https://x/", "n": 1.0, "f": 0.6, "o": {}}});
        assert_eq!(
            to_cra_json(&v).unwrap(),
            "{\n  \"a\" : {\n    \"f\" : 0.6,\n    \"n\" : 1,\n    \"o\" : {\n\n    },\n    \"url\" : \"https:\\/\\/x\\/\"\n  },\n  \"b\" : [\n\n  ]\n}"
        );
    }
}
