use axum::{
    http::{Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use std::path::PathBuf;

pub(super) struct Page {
    pub root: PathBuf,
}

// Only the desktop build's public files may be served when its development/legacy server is absent.
pub(super) fn asset(method: &Method, path: &str) -> Option<(String, &'static str)> {
    if method != Method::GET && method != Method::HEAD {
        return None;
    }
    let file = match path {
        "/" => "index.html",
        "/deviceScreen.html"
        | "/favicon.svg"
        | "/logoMark.svg"
        | "/aitreezLogo.png"
        | "/appleTouchIcon.png"
        | "/icon512.png"
        | "/xpeachLogo.png" => &path[1..],
        _ if path.starts_with("/assets/")
            && path[1..].split('/').all(|s| {
                !s.is_empty()
                    && !s.starts_with('.')
                    && s.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
            }) =>
        {
            &path[1..]
        }
        _ => return None,
    };
    let mime = match file.rsplit_once('.')?.1 {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "gif" => "image/gif",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        _ => return None,
    };
    Some((file.to_owned(), mime))
}

pub(super) async fn serve(
    root: PathBuf,
    (file, mime): (String, &'static str),
    head: bool,
) -> Response {
    let loaded = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let root = root.canonicalize()?;
        let path = root.join(file).canonicalize()?;
        if !path.starts_with(root) || !path.is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        let size = path.metadata()?.len();
        Ok((
            size,
            if head {
                Vec::new()
            } else {
                std::fs::read(path)?
            },
        ))
    })
    .await;
    match loaded {
        Ok(Ok((size, bytes))) => (
            [
                (header::CONTENT_TYPE, mime),
                (header::CONTENT_LENGTH, &size.to_string()),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            bytes,
        )
            .into_response(),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            StatusCode::NOT_FOUND.into_response()
        }
        _ => super::unavailableResponse(),
    }
}
