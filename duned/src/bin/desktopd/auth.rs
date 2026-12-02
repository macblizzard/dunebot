//! The bearer gate, and the refusal it writes.
//!
//! This daemon listens on `0.0.0.0:8791` inside a Docker network another container can reach. A
//! desktop with a browser in it is the most valuable thing on that network, so **every** route —
//! including `/health` — needs the token, and the refusal has to say what was missing: an operator
//! who sees a bare `401` cannot tell a wrong token from a missing header, and a bot reading the
//! body cannot fix either.

use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};

/// Where the token comes from. Named in every refusal, so the message is actionable.
pub const TOKEN_ENV: &str = "DESKTOPD_TOKEN";

/// The one sentence a refusal carries. It names the header *and* the environment variable, because
/// the caller and the operator are usually different people.
pub const REFUSAL: &str =
    "unauthorized: this sidecar requires `Authorization: Bearer $DESKTOPD_TOKEN` on every route";

/// A refusal in the shape the rest of Dunebot uses: `{detail, code}` with a status.
pub type Refusal = (StatusCode, Json<Value>);

/// Constant-time equality: the token is a secret and a byte-wise early exit leaks its prefix length
/// to anything that can time a request. The length difference is not secret (both sides of a wrong
/// guess are usually wrong early), so folding length into the accumulator is enough.
fn secure_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// True when the request carries `Authorization: Bearer <token>`.
///
/// The scheme match is case-insensitive per RFC 7235; anything else (`Basic`, a bare token in a
/// query string) is refused rather than guessed at.
pub fn bearer_matches(headers: &HeaderMap, token: &str) -> bool {
    let Some(value) = headers.get(axum::http::header::AUTHORIZATION) else {
        return false;
    };
    let Ok(value) = value.to_str() else {
        return false; // a header that is not UTF-8 is not a bearer we issued
    };
    let Some((scheme, rest)) = value.split_once(' ') else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    secure_eq(rest.trim().as_bytes(), token.as_bytes())
}

/// The gate itself. `Ok(())` when the bearer is right, otherwise the 401 an operator can act on.
pub fn require(headers: &HeaderMap, token: &str) -> Result<(), Refusal> {
    if bearer_matches(headers, token) {
        return Ok(());
    }
    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "detail": REFUSAL,
            "code": "unauthorized",
            // The header the caller has to send, spelled the way an HTTP client spells it.
            "header": "Authorization",
            "env": TOKEN_ENV,
        })),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header::AUTHORIZATION;

    fn headers(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, value.parse().unwrap());
        headers
    }

    #[test]
    fn a_correct_bearer_is_accepted_whatever_the_scheme_case() {
        assert!(bearer_matches(&headers("Bearer s3cret"), "s3cret"));
        assert!(bearer_matches(&headers("bearer s3cret"), "s3cret"));
        assert!(bearer_matches(&headers("BEARER s3cret"), "s3cret"));
    }

    #[test]
    fn a_wrong_or_absent_bearer_is_refused() {
        assert!(!bearer_matches(&HeaderMap::new(), "s3cret"));
        assert!(!bearer_matches(&headers("Bearer wrong"), "s3cret"));
        assert!(!bearer_matches(&headers("Bearer s3cret-extra"), "s3cret"));
        assert!(!bearer_matches(&headers("Basic s3cret"), "s3cret"));
        // A bare token, which is what an operator often pastes first.
        assert!(!bearer_matches(&headers("s3cret"), "s3cret"));
    }

    /// The refusal is the API here: a 401 that does not name the header sends the reader back to
    /// the source. Both halves are asserted, because "401" alone is what this test exists to stop.
    #[test]
    fn the_refusal_names_the_header_and_the_env_var() {
        let (status, body) = require(&HeaderMap::new(), "s3cret").unwrap_err();
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let detail = body.0["detail"].as_str().unwrap();
        assert!(detail.contains("Authorization: Bearer"));
        assert!(detail.contains(TOKEN_ENV), "the refusal must name the variable");
        assert_eq!(body.0["header"], "Authorization");
        assert_eq!(body.0["env"], TOKEN_ENV);
    }
}
