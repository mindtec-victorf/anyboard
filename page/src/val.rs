use serde_json::Value;

/// Returns field `k` of a JSON object, or `null` when it is missing or `v` is not an object.
pub fn get<'a>(v: &'a Value, k: &str) -> &'a Value {
    v.get(k).unwrap_or(&Value::Null)
}

/// Returns field `k` as text: a string as it is, a number or boolean written out, and "" for anything else.
pub fn s(v: &Value, k: &str) -> String {
    text(get(v, k))
}

/// Returns field `k` when it is a color `#rrggbb`, the only text the page puts in a style; None for anything else.
pub fn hex(v: &Value, k: &str) -> Option<String> {
    let is = |c: &String| c.strip_prefix('#').is_some_and(|h| h.len() == 6 && h.bytes().all(|b| b.is_ascii_hexdigit()));
    Some(s(v, k)).filter(is)
}

/// Returns a JSON value as text the way JS `String()` writes it for strings, numbers and booleans; "" for null, arrays and objects.
pub fn text(v: &Value) -> String {
    match v {
        Value::String(x) => x.clone(),
        Value::Number(n) => num_text(n.as_f64().unwrap_or(0.0)),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Writes a number as JS does: integers without a fraction.
pub fn num_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Returns a number as JSON the way JS sends it: an integer without a fraction, else a float (NaN and infinities as null).
pub fn num(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9e15 {
        Value::from(f as i64)
    } else {
        serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null)
    }
}

/// Returns field `k` as a number when it is one (or a numeric string), else None.
pub fn n(v: &Value, k: &str) -> Option<f64> {
    match get(v, k) {
        Value::Number(x) => x.as_f64(),
        Value::String(x) => x.trim().parse().ok(),
        _ => None,
    }
}

/// Returns whether a JSON value is truthy in JS terms: not null, false, 0, NaN or "".
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(x) => x.as_f64().map(|f| f != 0.0 && !f.is_nan()).unwrap_or(false),
        Value::String(x) => !x.is_empty(),
        _ => true,
    }
}

/// Returns whether field `k` is truthy (see `truthy`).
pub fn has(v: &Value, k: &str) -> bool {
    truthy(get(v, k))
}

/// Returns field `k` as an array (empty when it is not one).
pub fn arr<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    get(v, k).as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// Returns the state of a card view: `state` when the view has that key (its column stands for a status, or none), else its column.
pub fn state_of(c: &Value) -> String {
    match c.get("state") {
        Some(st) => text(st),
        None => s(c, "column"),
    }
}
