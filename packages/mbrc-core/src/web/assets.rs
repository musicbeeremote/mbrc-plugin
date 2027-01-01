//! The embedded Vue bundle.
//!
//! The assets live inside `mbrc_core.dll` rather than in a folder beside it, so
//! deployment stays the two DLLs it already is and there is no third artifact for
//! the updater, the installer or the uninstall sweep to track.

use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../web-app/dist"]
struct Assets;

/// Vite fingerprints every asset filename, so a hit can be cached indefinitely.
const IMMUTABLE: &str = "public, max-age=31536000, immutable";

/// Everything that is not fingerprinted must be revalidated: the entry document,
/// whose stale copy points at asset names a new build has removed, and the
/// service worker and manifest, whose names are equally fixed and whose stale
/// copies would outlive several releases.
const NO_CACHE: &str = "no-cache";

/// Where Vite puts the files whose names carry their content hash.
const FINGERPRINTED: &str = "assets/";

fn positive_quality(value: &str) -> bool {
    let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
    if fraction.len() > 3 || !fraction.bytes().all(|digit| digit.is_ascii_digit()) {
        return false;
    }
    let nonzero = fraction.bytes().any(|digit| digit != b'0');
    matches!((whole, nonzero), ("0", true) | ("1", false))
}

pub(super) fn accepts_gzip(headers: &HeaderMap) -> bool {
    let mut wildcard = false;
    for value in headers.get_all(header::ACCEPT_ENCODING) {
        for token in value.to_str().unwrap_or_default().split(',') {
            let (encoding, weight) = token.split_once(';').unwrap_or((token, "q=1"));
            let enabled = weight.trim().split_once('=').is_some_and(|(key, value)| {
                key.eq_ignore_ascii_case("q") && positive_quality(value)
            });
            if encoding.trim().eq_ignore_ascii_case("gzip") {
                return enabled;
            }
            if encoding.trim() == "*" {
                wildcard = enabled;
            }
        }
    }
    wildcard
}

pub async fn serve(uri: Uri, headers: HeaderMap) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let compressible =
        path.starts_with(FINGERPRINTED) && (path.ends_with(".js") || path.ends_with(".css"));
    let compressed = (compressible && accepts_gzip(&headers))
        .then(|| Assets::get(&format!("{path}.gz")))
        .flatten();
    let encoded = compressed.is_some();
    let asset = compressed.or_else(|| Assets::get(path));
    let (path, file) = match asset {
        Some(file) => (path, file),
        None => match Assets::get("index.html") {
            Some(index) => ("index.html", index),
            None => return (StatusCode::NOT_FOUND, "web app not built").into_response(),
        },
    };
    let mut response = (
        [
            (header::CONTENT_TYPE, mime_for(path)),
            (header::CACHE_CONTROL, cache_for(path)),
        ],
        file.data,
    )
        .into_response();
    if compressible {
        response.headers_mut().insert(
            header::VARY,
            header::HeaderValue::from_static("Accept-Encoding"),
        );
    }
    if encoded {
        response.headers_mut().insert(
            header::CONTENT_ENCODING,
            header::HeaderValue::from_static("gzip"),
        );
    }
    response
}

/// How long a served file may be kept.
///
/// Only Vite's fingerprinted names are safe to keep forever. Everything else -
/// the entry document, the service worker, the manifest, the icons - has a
/// fixed name, so a cached copy would outlive the build it came from.
fn cache_for(path: &str) -> &'static str {
    if path.starts_with(FINGERPRINTED) {
        IMMUTABLE
    } else {
        NO_CACHE
    }
}

fn mime_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "txt" => "text/plain; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_negotiation_respects_explicit_exclusions() {
        let mut headers = HeaderMap::new();
        assert!(!accepts_gzip(&headers));
        for (value, expected) in [
            ("br, GZip; q=0.5", true),
            ("identity", false),
            ("*", true),
            ("*, gzip;q=0", false),
            ("gzip;q=0.0, *", false),
            ("gzip;q=invalid", false),
            ("gzip;q=1e-1", false),
            ("gzip;q=0.0001", false),
            ("gzip;q=1.001", false),
            ("gzip;q=0.001", true),
            ("gzip;q=1.000", true),
        ] {
            headers.insert(header::ACCEPT_ENCODING, value.parse().unwrap());
            assert_eq!(accepts_gzip(&headers), expected, "{value}");
        }
    }

    #[tokio::test]
    async fn compressed_assets_preserve_content_and_caching() {
        use std::io::Read;
        for name in Assets::iter().filter(|name| {
            name.starts_with(FINGERPRINTED) && (name.ends_with(".js") || name.ends_with(".css"))
        }) {
            let path = name.as_ref();
            let uri: Uri = format!("/{path}").parse().unwrap();
            let plain = serve(uri.clone(), HeaderMap::new()).await;
            let mut headers = HeaderMap::new();
            headers.insert(header::ACCEPT_ENCODING, "gzip".parse().unwrap());
            let gzip = serve(uri, headers).await;
            assert!(!plain.headers().contains_key(header::CONTENT_ENCODING));
            assert_eq!(gzip.headers()[header::CONTENT_ENCODING], "gzip");
            for response in [&plain, &gzip] {
                assert_eq!(response.headers()[header::VARY], "Accept-Encoding");
                assert_eq!(response.headers()[header::CACHE_CONTROL], IMMUTABLE);
                assert_eq!(response.headers()[header::CONTENT_TYPE], mime_for(path));
            }
            let bytes = axum::body::to_bytes(gzip.into_body(), usize::MAX)
                .await
                .unwrap();
            let mut decoded = Vec::new();
            flate2::read::GzDecoder::new(bytes.as_ref())
                .read_to_end(&mut decoded)
                .unwrap();
            assert_eq!(
                decoded,
                axum::body::to_bytes(plain.into_body(), usize::MAX)
                    .await
                    .unwrap()
            );
        }
    }

    /// A file whose name is fixed must be revalidated. Kept for a year, a stale
    /// service worker would go on serving a build nothing else belongs to.
    #[test]
    fn only_fingerprinted_names_are_kept_forever() {
        assert_eq!(cache_for("assets/index-D1Vco_Zz.js"), IMMUTABLE);

        for fixed in [
            "index.html",
            "sw.js",
            "manifest.webmanifest",
            "icon-192.png",
        ] {
            assert_eq!(cache_for(fixed), NO_CACHE, "{fixed} must be revalidated");
        }
    }
}
