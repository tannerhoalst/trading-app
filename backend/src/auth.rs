use axum::http::{header, HeaderMap};

pub fn token_matches(headers: &HeaderMap, token: &str, custom_header: &str) -> bool {
    if let Some(value) = headers.get(header::AUTHORIZATION) {
        if let Ok(auth) = value.to_str() {
            if let Some(bearer) = auth.strip_prefix("Bearer ") {
                if bearer == token {
                    return true;
                }
            }
        }
    }

    if let Some(value) = headers.get(custom_header) {
        if let Ok(candidate) = value.to_str() {
            if candidate == token {
                return true;
            }
        }
    }

    false
}
