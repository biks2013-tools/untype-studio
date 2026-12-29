//! `JSONDecoder` for the provider response types. No Swift file is behind
//! this module: it reproduces what the synthesized `Decodable` conformances
//! of `GeminiREST.Response`, `AzureOpenAIResponse`, `ElevenLabsResponse`
//! and the error envelopes do — which key makes decoding fail, and the
//! `localizedDescription` of the `DecodingError` that results.

use serde_json::{Map, Value};

/// `DecodingError`, by case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodingError {
    /// Not JSON, or a number that does not fit the requested type.
    DataCorrupted,
    /// A required key is absent.
    KeyNotFound,
    /// A required value is `null`.
    ValueNotFound,
    /// A value of another JSON type.
    TypeMismatch,
}

impl DecodingError {
    /// `error.localizedDescription`.
    pub fn localized_description(&self) -> &'static str {
        match self {
            DecodingError::DataCorrupted | DecodingError::TypeMismatch => {
                "The data couldn’t be read because it isn’t in the correct format."
            }
            DecodingError::KeyNotFound | DecodingError::ValueNotFound => {
                "The data couldn’t be read because it is missing."
            }
        }
    }
}

impl std::fmt::Display for DecodingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.localized_description())
    }
}

impl std::error::Error for DecodingError {}

pub type Decoded<T> = Result<T, DecodingError>;

/// The JSON document in `data`.
pub fn parse(data: &[u8]) -> Decoded<Value> {
    serde_json::from_slice(data).map_err(|_| DecodingError::DataCorrupted)
}

/// `decoder.container(keyedBy:)` on `value`.
pub fn keyed(value: &Value) -> Decoded<&Map<String, Value>> {
    match value {
        Value::Object(map) => Ok(map),
        Value::Null => Err(DecodingError::ValueNotFound),
        _ => Err(DecodingError::TypeMismatch),
    }
}

/// The value under `key` for `decodeIfPresent`: `None` when the key is
/// absent or `null`.
fn present<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).filter(|value| !value.is_null())
}

/// The value under `key` for `decode`: the key must be there and not
/// `null`.
fn required<'a>(map: &'a Map<String, Value>, key: &str) -> Decoded<&'a Value> {
    match map.get(key) {
        None => Err(DecodingError::KeyNotFound),
        Some(Value::Null) => Err(DecodingError::ValueNotFound),
        Some(value) => Ok(value),
    }
}

fn string(value: &Value) -> Decoded<String> {
    value.as_str().map(str::to_string).ok_or(DecodingError::TypeMismatch)
}

fn double(value: &Value) -> Decoded<f64> {
    match value {
        Value::Number(number) => number.as_f64().ok_or(DecodingError::DataCorrupted),
        _ => Err(DecodingError::TypeMismatch),
    }
}

/// A Swift `Int`: any JSON number whose value is a whole number in range
/// (`1`, `1.0`, `1e2`); another number is "data corrupted".
fn int(value: &Value) -> Decoded<i64> {
    let Value::Number(number) = value else { return Err(DecodingError::TypeMismatch) };
    if let Some(v) = number.as_i64() {
        return Ok(v);
    }
    if number.is_u64() {
        return Err(DecodingError::DataCorrupted);
    }
    let v = number.as_f64().ok_or(DecodingError::DataCorrupted)?;
    if v.fract() == 0.0 && v >= -9_223_372_036_854_775_808.0 && v < 9_223_372_036_854_775_808.0 {
        Ok(v as i64)
    } else {
        Err(DecodingError::DataCorrupted)
    }
}

/// `try container.decode(String.self, forKey:)`.
pub fn decode_string(map: &Map<String, Value>, key: &str) -> Decoded<String> {
    string(required(map, key)?)
}

/// `try container.decodeIfPresent(String.self, forKey:)`.
pub fn decode_string_if_present(map: &Map<String, Value>, key: &str) -> Decoded<Option<String>> {
    present(map, key).map(string).transpose()
}

/// `try container.decode(Double.self, forKey:)`.
pub fn decode_double(map: &Map<String, Value>, key: &str) -> Decoded<f64> {
    double(required(map, key)?)
}

/// `try container.decodeIfPresent(Double.self, forKey:)`.
pub fn decode_double_if_present(map: &Map<String, Value>, key: &str) -> Decoded<Option<f64>> {
    present(map, key).map(double).transpose()
}

/// `try container.decodeIfPresent(Int.self, forKey:)`.
pub fn decode_int_if_present(map: &Map<String, Value>, key: &str) -> Decoded<Option<i64>> {
    present(map, key).map(int).transpose()
}

/// `try container.decode(T.self, forKey:)` for a nested `Decodable`.
pub fn decode_nested<T>(map: &Map<String, Value>, key: &str, decode: impl Fn(&Value) -> Decoded<T>) -> Decoded<T> {
    decode(required(map, key)?)
}

/// `try container.decodeIfPresent(T.self, forKey:)` for a nested
/// `Decodable`.
pub fn decode_nested_if_present<T>(
    map: &Map<String, Value>,
    key: &str,
    decode: impl Fn(&Value) -> Decoded<T>,
) -> Decoded<Option<T>> {
    present(map, key).map(decode).transpose()
}

/// `try container.decodeIfPresent([T].self, forKey:)`.
pub fn decode_array_if_present<T>(
    map: &Map<String, Value>,
    key: &str,
    decode: impl Fn(&Value) -> Decoded<T>,
) -> Decoded<Option<Vec<T>>> {
    let Some(value) = present(map, key) else { return Ok(None) };
    let Value::Array(items) = value else { return Err(DecodingError::TypeMismatch) };
    items.iter().map(decode).collect::<Decoded<Vec<T>>>().map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn required_and_optional_strings() {
        let value = json!({"a": "x", "n": null, "i": 3});
        let map = keyed(&value).unwrap();
        assert_eq!(decode_string(map, "a").unwrap(), "x");
        assert_eq!(decode_string(map, "missing"), Err(DecodingError::KeyNotFound));
        assert_eq!(decode_string(map, "n"), Err(DecodingError::ValueNotFound));
        assert_eq!(decode_string(map, "i"), Err(DecodingError::TypeMismatch));
        assert_eq!(decode_string_if_present(map, "missing").unwrap(), None);
        assert_eq!(decode_string_if_present(map, "n").unwrap(), None);
        assert_eq!(decode_string_if_present(map, "i"), Err(DecodingError::TypeMismatch));
    }

    #[test]
    fn numbers() {
        let value = json!({"i": 3, "f": 3.0, "h": 3.5, "s": "3", "e": 1e2, "big": 18446744073709551615u64});
        let map = keyed(&value).unwrap();
        assert_eq!(decode_int_if_present(map, "i").unwrap(), Some(3));
        assert_eq!(decode_int_if_present(map, "f").unwrap(), Some(3));
        assert_eq!(decode_int_if_present(map, "e").unwrap(), Some(100));
        assert_eq!(decode_int_if_present(map, "h"), Err(DecodingError::DataCorrupted));
        assert_eq!(decode_int_if_present(map, "big"), Err(DecodingError::DataCorrupted));
        assert_eq!(decode_int_if_present(map, "s"), Err(DecodingError::TypeMismatch));
        assert_eq!(decode_double(map, "i").unwrap(), 3.0);
        assert_eq!(decode_double(map, "h").unwrap(), 3.5);
        assert_eq!(decode_double(map, "s"), Err(DecodingError::TypeMismatch));
        assert_eq!(decode_double_if_present(map, "nope").unwrap(), None);
    }

    #[test]
    fn containers_and_messages() {
        assert_eq!(parse(b"{").unwrap_err(), DecodingError::DataCorrupted);
        assert_eq!(parse(b"").unwrap_err(), DecodingError::DataCorrupted);
        assert_eq!(keyed(&json!([1])).unwrap_err(), DecodingError::TypeMismatch);
        assert_eq!(keyed(&Value::Null).unwrap_err(), DecodingError::ValueNotFound);
        assert_eq!(
            DecodingError::KeyNotFound.localized_description(),
            "The data couldn’t be read because it is missing."
        );
        assert_eq!(
            DecodingError::TypeMismatch.to_string(),
            "The data couldn’t be read because it isn’t in the correct format."
        );
        let value = json!({"list": [1, "x"], "obj": 3});
        let map = keyed(&value).unwrap();
        assert_eq!(decode_array_if_present(map, "list", int), Err(DecodingError::TypeMismatch));
        assert_eq!(decode_array_if_present(map, "obj", int), Err(DecodingError::TypeMismatch));
        assert_eq!(decode_array_if_present(map, "none", int).unwrap(), None);
        assert_eq!(decode_nested(map, "none", int), Err(DecodingError::KeyNotFound));
        assert_eq!(decode_nested_if_present(map, "obj", int).unwrap(), Some(3));
    }
}
