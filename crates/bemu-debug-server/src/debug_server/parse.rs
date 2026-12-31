//! The requests' queries and bodies, read.

use super::*;

/// A query string's pairs, decoded: what [`ApiRequest::query`] holds (the desktop's HTTP
/// server and the web page's API decode a query the same way).
pub fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// Decode `%XX` and `+` in a query value.
pub(super) fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if let Some(byte) = text
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok()) =>
            {
                out.push(byte);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ------------------------------------------------------------- bodies

pub(super) fn parse_body(body: &str) -> Result<Value, ApiError> {
    if body.trim().is_empty() {
        return Err(ApiError::new("empty body: expected a JSON object"));
    }
    match serde_json::from_str::<Value>(body) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(ApiError::new("expected a JSON object")),
        Err(e) => Err(ApiError::new(format!("expected a JSON object: {e}"))),
    }
}

/// A reply, as JSON.
pub(super) fn to_json<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).expect("the API's replies are JSON")
}

/// A reply: 200, `value` as JSON.
pub(super) fn reply<T: serde::Serialize>(value: &T) -> ApiResponse {
    ApiResponse::ok(to_json(value))
}

/// A query flag, `default` when absent.
pub(super) fn flag(value: Option<Flag>, default: bool) -> bool {
    value.map_or(default, |f| f.0)
}

/// An integer of a request, checked to be within `min..=max`.
pub(super) fn ranged(name: &str, value: Option<Int>, min: i64, max: i64) -> Result<Option<i64>, ApiError> {
    value
        .map(|v| {
            v.within(min, max).ok_or_else(|| {
                ApiError::field(name, format!("\"{name}\" must be between {min} and {max}"))
            })
        })
        .transpose()
}

pub(super) fn query_as<T: serde::de::DeserializeOwned>(request: &ApiRequest) -> Result<T, ApiError> {
    // An empty value (`?mode=`) is no value.
    let map: serde_json::Map<String, Value> = request
        .query
        .iter()
        .filter(|(_, v)| !v.is_empty())
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    serde_path_to_error::deserialize(Value::Object(map)).map_err(typed_error)
}

/// `name` given empty (`?name=`): refused where no value means "all" and removes everything,
/// rather than taken for no value.
pub(super) fn refuse_empty(request: &ApiRequest, name: &str, what: &str) -> Result<(), ApiError> {
    if request.query.iter().any(|(k, v)| k == name && v.is_empty()) {
        return Err(ApiError::field(
            name,
            format!("\"{name}\" is empty: give {what}, or leave it out"),
        ));
    }
    Ok(())
}

/// The JSON body as `T` (see [`bemu_api`]), its fields lifted from any depth first (the
/// AMSpiriT convention: `{"a":1}` and `{"x":{"a":1}}` both carry `a`).
pub(super) fn body_as<T: serde::de::DeserializeOwned>(request: &ApiRequest) -> Result<T, ApiError> {
    let body = parse_body(&request.text())?;
    serde_path_to_error::deserialize(lift_fields(&body)).map_err(typed_error)
}

pub(super) fn typed_error(error: serde_path_to_error::Error<serde_json::Error>) -> ApiError {
    let path = error.path().to_string();
    let message = error.into_inner().to_string();
    if path == "." {
        ApiError::new(message)
    } else {
        ApiError::field(&path, format!("field \"{path}\": {message}"))
    }
}

/// Every field of `value` at the top level, wherever it is nested: for each name, the one at
/// the top, else the first found depth first.
pub(super) fn lift_fields(value: &Value) -> Value {
    fn walk(value: &Value, out: &mut serde_json::Map<String, Value>) {
        match value {
            Value::Object(map) => {
                for (key, v) in map {
                    out.entry(key.clone()).or_insert_with(|| v.clone());
                }
                for v in map.values() {
                    walk(v, out);
                }
            }
            Value::Array(items) => items.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = serde_json::Map::new();
    walk(value, &mut out);
    Value::Object(out)
}

pub(super) fn parse_int(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix('-') {
        Some(positive) => bemu_base::numbers::parse(positive).map(|value| -i64::from(value)),
        None => bemu_base::numbers::parse(text).map(i64::from),
    }
}

/// Hex bytes; spaces and ':' are ignored.
pub(super) fn parse_hex(text: &str) -> Option<Vec<u8>> {
    let digits: Vec<char> = text
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ':')
        .collect();
    if !digits.len().is_multiple_of(2) {
        return None;
    }
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(&pair.iter().collect::<String>(), 16).ok())
        .collect()
}
