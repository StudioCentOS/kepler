//! One origin, Rust only (decision 0022, completed by R8.3).
//!
//! The control plane serves the built Command Center from `KEPLER_WEB_DIR`. Every
//! `/api/v1` route has a Rust handler; anything else under `/api/v1` is a plain 404.
//! The Node fallback proxy that carried the migration is gone.

use axum::{
    body::Body,
    extract::State,
    http::{header, HeaderValue, Method, Request, StatusCode},
    response::Response,
};
use std::path::{Component, Path, PathBuf};

use crate::{error::ApiError, state::AppState};

use axum::response::IntoResponse;

pub async fn handle(State(_state): State<AppState>, request: Request<Body>) -> Response {
    let path = request.uri().path();
    if path == "/api/v1" || path.starts_with("/api/v1/") {
        ApiError::not_found("Not found").into_response()
    } else {
        serve_static(request).await
    }
}

/// Joins a URL path onto the web root, refusing anything that would escape it.
fn resolve_static_path(root: &Path, url_path: &str) -> Option<PathBuf> {
    let mut resolved = root.to_path_buf();
    for component in Path::new(url_path.trim_start_matches('/')).components() {
        match component {
            Component::Normal(part) => resolved.push(part),
            _ => return None,
        }
    }
    Some(resolved)
}

fn content_type(path: &Path) -> HeaderValue {
    let value = match path.extension().and_then(|ext| ext.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("json") | Some("map") => "application/json",
        Some("webmanifest") => "application/manifest+json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("ico") => "image/x-icon",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        Some("wasm") => "application/wasm",
        Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    };
    HeaderValue::from_static(value)
}

/// What the browser may keep of a static file.
///
/// Vite names everything under `/assets/` after a hash of its content, so a new build is a new URL
/// and the old URL can be kept for a year. The shell (`index.html`, which names those files) must
/// be asked for again every time, and never kept: a tab that the browser restores is drawn from what it
/// kept, with the interface of before the update. Without this the 3.6 MB of the interface were sent again on every
/// visit.
fn cache_control(url_path: &str, is_shell: bool) -> &'static str {
    if is_shell {
        "no-store"
    } else if url_path.starts_with("/assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "public, max-age=3600"
    }
}

/// The copies the build leaves beside a file (`desktop/scripts/precompress.ts`), the smallest first.
const PACKED: [(&str, &str); 2] = [("br", "br"), ("gzip", "gz")];

/// The compressed copy to send, among those the browser takes. `q=0` is a refusal.
fn packed(accept: &str) -> impl Iterator<Item = (&'static str, &'static str)> + '_ {
    PACKED.into_iter().filter(move |(name, _)| {
        accept.split(',').any(|part| {
            let mut words = part.split(';').map(str::trim);
            let named = words
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case(name));
            let refused = words.any(|word| {
                word.strip_prefix("q=")
                    .and_then(|q| q.parse::<f32>().ok())
                    .is_some_and(|q| q <= 0.0)
            });
            named && !refused
        })
    })
}

/// Headers every page and file of the interface carries.
///
/// The interface runs agents and a terminal, so another site must not frame it (clickjacking), and
/// the browser must not guess a type for a file. A full content security policy is a separate
/// change: it needs the inline styles of the interface audited first.
const HARDENING_HEADERS: [(&str, &str); 4] = [
    ("x-content-type-options", "nosniff"),
    ("x-frame-options", "DENY"),
    ("content-security-policy", "frame-ancestors 'none'"),
    ("referrer-policy", "strict-origin-when-cross-origin"),
];

async fn serve_static(request: Request<Body>) -> Response {
    let method = request.method().clone();
    if !matches!(method, Method::GET | Method::HEAD) {
        return ApiError::not_found("Not found").into_response();
    }
    let Some(root) = std::env::var("KEPLER_WEB_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
    else {
        return ApiError::not_configured("no built interface configured (KEPLER_WEB_DIR)")
            .into_response();
    };
    let root = PathBuf::from(root);
    let url_path = request.uri().path().to_string();
    let Some(candidate) = resolve_static_path(&root, &url_path) else {
        return ApiError::not_found("Not found").into_response();
    };

    // An extensionless path is a client-side route: the shell answers it.
    let (file, is_shell) = if candidate.is_file() {
        let is_shell = candidate
            .file_name()
            .is_some_and(|name| name == "index.html");
        (candidate, is_shell)
    } else if Path::new(&url_path)
        .extension()
        .is_none_or(|ext| ext.is_empty())
    {
        (root.join("index.html"), true)
    } else {
        return ApiError::not_found("Not found").into_response();
    };

    let accept = request
        .headers()
        .get(header::ACCEPT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let mut sent = None;
    if url_path.starts_with("/assets/") {
        for (encoding, suffix) in packed(accept) {
            let mut copy = file.clone().into_os_string();
            copy.push(".");
            copy.push(suffix);
            if let Ok(bytes) = tokio::fs::read(PathBuf::from(copy)).await {
                sent = Some((bytes, Some(encoding)));
                break;
            }
        }
    }
    let (bytes, encoding) = match sent {
        Some(sent) => sent,
        None => match tokio::fs::read(&file).await {
            Ok(bytes) => (bytes, None),
            Err(_) => return ApiError::not_found("Not found").into_response(),
        },
    };
    let mut response = axum::http::Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type(&file))
        .header(header::CONTENT_LENGTH, bytes.len())
        .header(header::CACHE_CONTROL, cache_control(&url_path, is_shell))
        .header(header::VARY, "accept-encoding");
    if let Some(encoding) = encoding {
        response = response.header(header::CONTENT_ENCODING, encoding);
    }
    for (name, value) in HARDENING_HEADERS {
        response = response.header(name, value);
    }
    if method == Method::HEAD {
        return response
            .body(Body::empty())
            .unwrap_or_else(|error| ApiError::internal(error).into_response());
    }
    match response.body(Body::from(bytes)) {
        Ok(response) => response,
        Err(error) => ApiError::internal(error).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashed_assets_are_kept_and_the_shell_is_always_asked_again() {
        assert_eq!(
            cache_control("/assets/main-DjmMgGKr.js", false),
            "public, max-age=31536000, immutable"
        );
        assert_eq!(cache_control("/", true), "no-store");
        assert_eq!(cache_control("/projects/abc", true), "no-store");
        assert_eq!(cache_control("/index.html", true), "no-store");
        assert_eq!(cache_control("/favicon.ico", false), "public, max-age=3600");
    }

    #[test]
    fn a_compressed_copy_is_sent_only_to_who_takes_it() {
        let names = |accept: &str| packed(accept).map(|(name, _)| name).collect::<Vec<_>>();
        assert_eq!(names("gzip, deflate, br, zstd"), ["br", "gzip"]);
        assert_eq!(names("gzip;q=1.0, br;q=0"), ["gzip"]);
        assert_eq!(names("GZIP"), ["gzip"]);
        assert!(names("").is_empty());
        assert!(names("identity, brx").is_empty());
    }

    #[test]
    fn no_page_can_be_framed_or_sniffed() {
        let names: Vec<&str> = HARDENING_HEADERS.iter().map(|(name, _)| *name).collect();
        for expected in [
            "x-content-type-options",
            "x-frame-options",
            "content-security-policy",
        ] {
            assert!(names.contains(&expected), "{expected} is missing");
        }
        let csp = HARDENING_HEADERS
            .iter()
            .find(|(name, _)| *name == "content-security-policy")
            .map(|(_, value)| *value);
        assert_eq!(csp, Some("frame-ancestors 'none'"));
    }

    #[test]
    fn static_paths_stay_inside_the_root() {
        let root = Path::new("web");
        assert_eq!(
            resolve_static_path(root, "/assets/app.js"),
            Some(PathBuf::from("web/assets/app.js"))
        );
        assert_eq!(resolve_static_path(root, "/../secrets.env"), None);
        assert_eq!(resolve_static_path(root, "/a/../../escape"), None);
        assert_eq!(resolve_static_path(root, "/"), Some(PathBuf::from("web")));
    }
}
