//! Shared response validation for public exchange REST APIs.
use serde_json::Value;
pub(crate) async fn get(client: &reqwest::Client, url: impl AsRef<str>) -> Result<Value, String> {
    let value: Value = client
        .get(url.as_ref())
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    check_response(&value)?;
    Ok(value)
}

pub(crate) fn check_response(value: &Value) -> Result<(), String> {
    if value.get("success") == Some(&Value::Bool(false))
        || value
            .get("retCode")
            .is_some_and(|code| code.as_i64() != Some(0))
        || value.get("code").is_some_and(|code| {
            !matches!(code.as_str(), Some("0" | "00000")) && code.as_i64() != Some(0)
        })
    {
        return Err(format!("exchange rejected request: {value}"));
    }
    Ok(())
}

pub(crate) fn number(value: &Value, field: &str) -> Option<f64> {
    let value = value.get(field)?;
    let n = value.as_f64().or_else(|| value.as_str()?.parse().ok())?;
    n.is_finite().then_some(n)
}
pub(crate) fn timestamp(value: &Value, field: &str) -> Option<u64> {
    let value = value.get(field)?;
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}
pub(crate) fn first(value: &Value) -> Option<&Value> {
    value.get("data")?.as_array()?.first()
}
pub(crate) fn symbol(value: &Value, key: &str, expected: &str) -> bool {
    value.get(key).and_then(Value::as_str) == Some(expected)
}
