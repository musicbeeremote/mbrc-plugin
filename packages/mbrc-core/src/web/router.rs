//! Route table and the per-connection HTTP server.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, middleware};
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::server::permissions::Principal;
use crate::state::Core;
use crate::web::{assets, cover, events, origin, rpc, ws};

/// Per-request context handed to every handler.
#[derive(Clone)]
pub struct WebState {
    pub core: Arc<Core>,
    pub peer: SocketAddr,
}

impl WebState {
    /// Whether a request carrying `token` may proceed.
    ///
    /// The gate is one early return rather than a separate route table, so the
    /// enforced and unenforced configurations run the same code.
    pub fn admits(&self, token: Option<&str>) -> bool {
        if !self.core.config.web_auth_required {
            return true;
        }
        token.is_some_and(|token| self.core.pairing.is_paired(token))
    }

    /// Whether a request may proceed, from whichever place its token rides in.
    ///
    /// The cookie is what a browser sends without being asked, on an `<img>` and
    /// a socket alike, which is why nothing has to put the token in a URL. The
    /// header is for a caller that builds its own requests.
    pub fn admits_request(&self, headers: &axum::http::HeaderMap) -> bool {
        if !self.core.config.web_auth_required {
            return true;
        }
        let cookie = cookie_token(headers);
        self.admits(cookie.as_deref()) || self.admits(bearer(headers))
    }
}

impl WebState {
    /// Who a request is for Party Mode: the paired client its token names, or
    /// anonymous. Checked in the same order as [`admits_request`](Self::admits_request).
    pub fn principal(&self, headers: &axum::http::HeaderMap) -> Principal {
        let cookie = cookie_token(headers);
        [cookie.as_deref(), bearer(headers)]
            .into_iter()
            .flatten()
            .find_map(|token| self.core.pairing.paired_id(token, Some(self.peer.ip())))
            .map_or(Principal::Anonymous, Principal::Paired)
    }
}

/// The name the pairing token is stored under in the browser.
const TOKEN_COOKIE: &str = "mbrc_token";

/// How long a browser stays paired without being used. Long, because the whole
/// point is pairing a phone once.
const COOKIE_MAX_AGE_SECS: i64 = 365 * 24 * 60 * 60;

/// Reads the pairing token out of a `Cookie` header.
fn cookie_token(headers: &axum::http::HeaderMap) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    raw.split(';')
        .filter_map(|pair| pair.split_once('='))
        .find(|(name, _)| name.trim() == TOKEN_COOKIE)
        .map(|(_, value)| value.trim().to_string())
}

/// The cookie a paired browser is given.
///
/// `HttpOnly` because no script needs to read it and a stored one must not be
/// able to: it is the difference between a credential a page holds and one the
/// browser holds on its behalf. `SameSite=Strict` because every request that
/// should carry it starts on this origin. No `Secure`, which would stop it
/// being sent at all over the plain HTTP a LAN address is served on.
fn token_cookie(token: &str) -> String {
    format!(
        "{TOKEN_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={COOKIE_MAX_AGE_SECS}"
    )
}

/// Restrictive policy for a page that loads only its own embedded assets and
/// talks only to its own origin. `connect-src` admits `ws:` because the live half
/// of the UI is a WebSocket back to this same host.
const CSP: &str = "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; \
                   connect-src 'self' ws: wss:; object-src 'none'; base-uri 'none'";

/// The routes that require a paired token in a header.
///
/// The pairing endpoints and the bundle are deliberately outside it: a browser
/// that cannot load the page has no way to reach the screen asking for the code.
/// So are the three routes a browser reaches without a request of its own to
/// attach a header to - `/ws`, the event stream and the covers - which check the
/// same token from the cookie themselves.
fn guarded_routes(state: &WebState) -> Router<WebState> {
    Router::new()
        .route("/api/v6/capabilities", get(capabilities))
        .route("/api/v6/{op}", post(rpc::call))
        .route_layer(middleware::from_fn_with_state(state.clone(), gate))
}

pub(super) fn app(state: WebState) -> Router {
    Router::new()
        .merge(guarded_routes(&state))
        // Registered before the `{hash}` route it would otherwise look like.
        .route("/api/cover/now-playing", get(cover::now_playing))
        .route("/api/cover/{hash}", get(cover::get))
        .route("/api/pair", post(pair))
        .route("/api/pair/status", get(pair_status))
        .route("/api/events", get(events::stream))
        .route("/ws", get(ws::upgrade))
        .fallback(assets::serve)
        .layer(middleware::from_fn(origin::guard))
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CSP),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            HeaderName::from_static("x-content-type-options"),
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .with_state(state)
}

/// Rejects a request with no paired token, when pairing is enforced.
async fn gate(State(state): State<WebState>, request: Request, next: Next) -> Response {
    if !state.admits_request(request.headers()) {
        return unauthorized();
    }
    next.run(request).await
}

/// The one shape an unpaired caller ever sees, on HTTP and on the socket alike.
pub fn unauthorized() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(
            json!({ "error": { "code": "pairing_required", "message": "pair this client first" } }),
        ),
    )
        .into_response()
}

/// The V6 catalog, plus what this caller may do.
async fn capabilities(
    State(state): State<WebState>,
    headers: axum::http::HeaderMap,
) -> Json<Value> {
    let mut capabilities = crate::server::commands_v6::http_capabilities();
    let principal = state.principal(&headers);
    capabilities["permissions"] = state.core.party_mode.permissions(&principal);
    Json(capabilities)
}

/// Tells an unpaired browser whether it needs to pair at all, so the UI can skip
/// the pairing screen entirely in the default configuration.
async fn pair_status(State(state): State<WebState>, headers: axum::http::HeaderMap) -> Json<Value> {
    // `paired` is about this requester, not the server: the token is in a cookie
    // the page cannot read, so asking is the only way a browser can know.
    Json(json!({
        "auth_required": state.core.config.web_auth_required,
        "paired": state.admits_request(&headers),
        "party_mode": state.core.party_mode.is_enabled(),
    }))
}

async fn pair(State(state): State<WebState>, Json(body): Json<Value>) -> Response {
    let code = body.get("code").and_then(Value::as_str).unwrap_or_default();
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .unwrap_or("browser");

    match state.core.pairing.redeem(code, label, state.peer.ip()) {
        Ok(paired) => {
            state
                .core
                .party_mode
                .assign_role(&Principal::Paired(paired.id), paired.role);
            (
                [(header::SET_COOKIE, token_cookie(&paired.token))],
                Json(json!({ "token": paired.token, "role": paired.role.as_str() })),
            )
                .into_response()
        }
        Err(refused) => {
            let error = mbrc_wire::v6::error_object(
                refused.code(),
                &refused.message(),
                None,
                refused.retry_after_ms(),
            );
            let body = Json(json!({ "error": error }));
            match refused.retry_after_ms() {
                Some(ms) => (
                    StatusCode::TOO_MANY_REQUESTS,
                    [(header::RETRY_AFTER, ms.div_ceil(1000).max(1).to_string())],
                    body,
                )
                    .into_response(),
                None => (StatusCode::UNAUTHORIZED, body).into_response(),
            }
        }
    }
}

/// Serves one already-accepted connection as HTTP/1.1.
///
/// `with_upgrades` is what lets a `/ws` request leave HTTP behind and become a
/// WebSocket on the same socket. HTTP/1.1 only: there is no TLS here, so no
/// browser will ever negotiate h2, and excluding it keeps `h2` out of the DLL.
pub async fn serve(stream: TcpStream, peer: SocketAddr, core: Arc<Core>) -> std::io::Result<()> {
    let service = TowerToHyperService::new(app(WebState { core, peer }));

    if let Err(e) = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades()
        .await
    {
        tracing::debug!(%peer, error = %e, "http connection ended with error");
    }
    Ok(())
}

/// Reads the bearer token off a request's `Authorization` header.
pub fn bearer(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn a_bearer_header_yields_its_token() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer abc123".parse().unwrap());
        assert_eq!(bearer(&headers), Some("abc123"));
    }

    #[test]
    fn other_authorization_schemes_yield_nothing() {
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Basic abc123".parse().unwrap());
        assert_eq!(bearer(&headers), None);
        assert_eq!(bearer(&HeaderMap::new()), None);
    }
}
