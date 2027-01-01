//! `POST /api/v6/{op}` - the V6 op catalog over HTTP.
//!
//! The body is the V6 request `data` and the response is the V6 response `data`,
//! so a caller who knows `docs/protocol-v6.md` already knows this API. The
//! handler adds routing and a status code; the op itself takes the
//! [request path](crate::server::request_v6) the socket transports take, which
//! is why they can never drift.

use std::io::Write;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use flate2::Compression;
use flate2::write::GzEncoder;
use serde_json::{Value, json};

use mbrc_wire::v6::ErrorCode;

use crate::server::commands_v6::V6Error;
use crate::server::request_v6;
use crate::web::router::WebState;

/// Ops the session state machine answers itself. They are meaningless without a
/// connection to hold the state, so HTTP does not offer them.
const SESSION_ONLY_OPS: &[&str] = &["handshake", "ping"];

/// The HTTP status carrying a V6 error code.
///
/// A client that understands the V6 codes needs no status at all, but a browser,
/// a proxy and `curl` all do, so the mapping has to be deliberate rather than a
/// blanket 400.
fn status_for(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::MalformedFrame
        | ErrorCode::MissingField
        | ErrorCode::InvalidField
        | ErrorCode::UnsupportedVersion
        | ErrorCode::HandshakeRequired => StatusCode::BAD_REQUEST,
        ErrorCode::PairingRequired | ErrorCode::InvalidCode | ErrorCode::InvalidToken => {
            StatusCode::UNAUTHORIZED
        }
        ErrorCode::NotAllowed | ErrorCode::Forbidden => StatusCode::FORBIDDEN,
        ErrorCode::UnknownOp | ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::QueueUncertain
        | ErrorCode::StaleList
        | ErrorCode::StaleTrack
        | ErrorCode::PreconditionFailed => StatusCode::CONFLICT,
        ErrorCode::RateLimited | ErrorCode::TooManyConnections => StatusCode::TOO_MANY_REQUESTS,
        ErrorCode::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        ErrorCode::Internal => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// A V6 failure as an HTTP response, with the status its code maps to.
pub(crate) fn error_response(err: &V6Error) -> Response {
    error_response_with(status_for(err.code), err)
}

pub(crate) fn error_response_with(status: StatusCode, err: &V6Error) -> Response {
    let body = Json(json!({ "error": err.to_wire() }));
    match err.retry_after_ms {
        Some(ms) => (
            status,
            [(header::RETRY_AFTER, ms.div_ceil(1000).max(1).to_string())],
            body,
        )
            .into_response(),
        None => (status, body).into_response(),
    }
}

/// Whether a `Content-Type` value is JSON, parameters and case aside.
fn is_json(content_type: &str) -> bool {
    let essence = content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    essence == "application/json" || essence.ends_with("+json")
}

/// The op's `data` from a request body, or the failure in the V6 error shape.
///
/// A JSON `Content-Type` is mandatory, even on an empty body. It is what forces a
/// browser to send a CORS preflight, so a cross-site form or `fetch` cannot fire an
/// op that needs no arguments, such as `player_stop`. An empty body then means `{}`.
pub(crate) fn request_data(
    headers: &HeaderMap,
    body: &[u8],
) -> Result<Value, (StatusCode, V6Error)> {
    let json_declared = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(is_json);
    if !json_declared {
        return Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            V6Error::new(
                ErrorCode::MalformedFrame,
                "`Content-Type: application/json` is required",
            ),
        ));
    }
    if body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(body).map_err(|e| {
        (
            StatusCode::BAD_REQUEST,
            V6Error::new(
                ErrorCode::MalformedFrame,
                format!("the body is not JSON: {e}"),
            ),
        )
    })
}

pub async fn call(
    State(state): State<WebState>,
    Path(op): Path<String>,
    headers: HeaderMap,
    body: Result<Bytes, BytesRejection>,
) -> Response {
    if SESSION_ONLY_OPS.contains(&op.as_str()) {
        return error_response(&V6Error::new(
            ErrorCode::UnknownOp,
            format!("`{op}` is a session op and is only available over the WebSocket transport"),
        ));
    }

    if op == "pair" {
        return error_response(&V6Error::new(
            ErrorCode::UnknownOp,
            "a browser pairs through `POST /api/pair`; `pair` is for V6 apps on a socket",
        ));
    }

    let body = match body {
        Ok(body) => body,
        Err(rejection) => {
            return error_response_with(
                rejection.status(),
                &V6Error::new(ErrorCode::MalformedFrame, rejection.body_text()),
            );
        }
    };
    let data = match request_data(&headers, &body) {
        Ok(data) => data,
        Err((status, refused)) => return error_response_with(status, &refused),
    };
    let outcome = tokio::task::spawn_blocking(move || {
        let principal = || state.principal(&headers);
        // The router's gate refused an unpaired caller with a 401 before the body was read.
        let caller = request_v6::Caller {
            principal: &principal,
            label: "http",
            pairing_required: false,
        };
        let answer = request_v6::answer(&op, &data, &caller, &request_v6::Host::of(&state.core));
        respond(&op, &headers, answer)
    })
    .await;

    match outcome {
        Ok(response) => response,
        Err(e) => error_response(&V6Error::new(ErrorCode::Internal, e.to_string())),
    }
}

/// An op's answer as the HTTP response.
fn respond(op: &str, headers: &HeaderMap, answer: Result<Value, V6Error>) -> Response {
    match answer {
        Ok(value)
            if matches!(
                op,
                "library_genres"
                    | "library_artists"
                    | "library_albums"
                    | "library_tracks"
                    | "now_playing_list"
            ) =>
        {
            page_response(headers, value)
        }
        Ok(value) => Json(value).into_response(),
        Err(err) => error_response(&err),
    }
}

fn gzip_page(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < bytes.len()).then_some(compressed)
}

fn page_response(headers: &HeaderMap, value: Value) -> Response {
    let Ok(bytes) = serde_json::to_vec(&value) else {
        return Json(value).into_response();
    };
    let metadata = [
        (header::CONTENT_TYPE, "application/json"),
        (header::VARY, "Accept-Encoding"),
    ];
    if bytes.len() >= 4096
        && super::assets::accepts_gzip(headers)
        && let Some(encoded) = gzip_page(&bytes)
    {
        return (metadata, [(header::CONTENT_ENCODING, "gzip")], encoded).into_response();
    }
    (metadata, bytes).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_large_browse_pages_are_compressed_for_gzip_clients() {
        use std::io::Read;
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
        let page = json!({"items": vec!["a track"; 800]});
        for op in [
            "library_albums",
            "library_tracks",
            "library_artists",
            "library_genres",
            "now_playing_list",
        ] {
            let gzip = respond(op, &headers, Ok(page.clone()));
            let plain = respond(op, &HeaderMap::new(), Ok(page.clone()));
            assert_eq!(gzip.headers()[header::CONTENT_ENCODING], "gzip");
            assert!(!plain.headers().contains_key(header::CONTENT_ENCODING));
            for response in [&plain, &gzip] {
                assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
                assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
            }
            let bytes = axum::body::to_bytes(gzip.into_body(), usize::MAX)
                .await
                .unwrap();
            let mut decoded = Vec::new();
            flate2::read::GzDecoder::new(bytes.as_ref())
                .read_to_end(&mut decoded)
                .unwrap();
            assert!(bytes.len() < decoded.len());
            assert_eq!(
                decoded,
                axum::body::to_bytes(plain.into_body(), usize::MAX)
                    .await
                    .unwrap()
            );
            assert_eq!(serde_json::from_slice::<Value>(&decoded).unwrap(), page);
        }
        for response in [
            respond("library_tracks", &headers, Ok(json!({"items": []}))),
            respond("system_info", &headers, Ok(page.clone())),
            respond(
                "library_tracks",
                &headers,
                Err(V6Error::new(ErrorCode::Internal, "failed".repeat(900))),
            ),
        ] {
            assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
        }
    }

    #[test]
    fn json_content_types_are_recognized_with_parameters_and_any_case() {
        assert!(is_json("application/json"));
        assert!(is_json("Application/JSON; charset=utf-8"));
        assert!(is_json("application/problem+json"));
    }

    /// These three are what a browser may send cross-site with no preflight.
    #[test]
    fn a_preflight_free_content_type_is_not_json() {
        assert!(!is_json("text/plain"));
        assert!(!is_json("application/x-www-form-urlencoded"));
        assert!(!is_json("multipart/form-data; boundary=x"));
    }

    /// A client told to wait reads it from the body or, like a proxy, the header.
    #[test]
    fn a_rate_limited_error_carries_its_wait_in_body_and_header() {
        let err = V6Error::new(ErrorCode::RateLimited, "wait").retry_after(1500);
        let response = error_response(&err);
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "2");
        assert_eq!(err.to_wire()["retry_after_ms"], 1500);
    }

    #[test]
    fn every_error_code_maps_to_its_class_of_status() {
        assert_eq!(status_for(ErrorCode::InvalidField), StatusCode::BAD_REQUEST);
        assert_eq!(status_for(ErrorCode::InvalidCode), StatusCode::UNAUTHORIZED);
        assert_eq!(
            status_for(ErrorCode::RateLimited),
            StatusCode::TOO_MANY_REQUESTS
        );
        // A refusal a proxy must not retry on its own.
        assert_eq!(
            status_for(ErrorCode::PreconditionFailed),
            StatusCode::CONFLICT
        );
        assert_eq!(status_for(ErrorCode::QueueUncertain), StatusCode::CONFLICT);
        assert_eq!(status_for(ErrorCode::NotAllowed), StatusCode::FORBIDDEN);
        assert_eq!(status_for(ErrorCode::Forbidden), StatusCode::FORBIDDEN);
        assert_eq!(status_for(ErrorCode::NotFound), StatusCode::NOT_FOUND);
        assert_eq!(status_for(ErrorCode::StaleList), StatusCode::CONFLICT);
        assert_eq!(
            status_for(ErrorCode::Unavailable),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            status_for(ErrorCode::Internal),
            StatusCode::INTERNAL_SERVER_ERROR
        );
    }

    #[test]
    fn no_error_code_maps_to_a_success_status() {
        for code in [
            ErrorCode::MalformedFrame,
            ErrorCode::UnsupportedVersion,
            ErrorCode::MissingField,
            ErrorCode::InvalidField,
            ErrorCode::UnknownOp,
            ErrorCode::HandshakeRequired,
            ErrorCode::PairingRequired,
            ErrorCode::InvalidCode,
            ErrorCode::RateLimited,
            ErrorCode::NotAllowed,
            ErrorCode::TooManyConnections,
            ErrorCode::Forbidden,
            ErrorCode::InvalidToken,
            ErrorCode::StaleList,
            ErrorCode::Internal,
            ErrorCode::NotFound,
            ErrorCode::PreconditionFailed,
            ErrorCode::QueueUncertain,
            ErrorCode::Unavailable,
            ErrorCode::StaleTrack,
        ] {
            assert!(status_for(code).is_client_error() || status_for(code).is_server_error());
        }
    }
}
