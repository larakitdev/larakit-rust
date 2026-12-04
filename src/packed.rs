//! Compressed copies of the panel's files.
use std::collections::HashMap;
use std::io::Write;
use std::sync::{Mutex, PoisonError};

use flate2::{Compression, write::GzEncoder};
use laravel::axum::body::{Body, Bytes, to_bytes};
use laravel::embed::Embedded;
use laravel::http::{HeaderValue, Method, Middleware, Next, Request, Response, StatusCode, header};

struct File {
    path: &'static str,
    plain: &'static [u8],
    br: &'static [u8],
    gzip: &'static [u8],
}

static FILES: [File; 2] = [
    File {
        path: "/vendor/larakit/app.js",
        plain: include_bytes!("../assets/app.js"),
        br: include_bytes!("../packed/app.js.br"),
        gzip: include_bytes!("../packed/app.js.gz"),
    },
    File {
        path: "/vendor/larakit/style.css",
        plain: include_bytes!("../assets/style.css"),
        br: include_bytes!("../packed/style.css.br"),
        gzip: include_bytes!("../packed/style.css.gz"),
    },
];

/// The files worth compressing. Images and fonts are compressed already.
const TEXT: [&str; 10] = [
    "css", "html", "js", "json", "map", "mjs", "svg", "txt", "wasm", "xml",
];

/// Sends a plugin's files with gzip. It compresses a file when somebody first asks for it, so
/// that plugins need no extra files. A file that differs from the plugin's is sent as it is.
pub(crate) struct Zipped {
    prefix: String,
    files: Embedded,
    /// `None` is a file that hardly shrinks.
    cache: Mutex<HashMap<String, Option<Bytes>>>,
}

impl Zipped {
    pub fn new(id: &str, files: Embedded) -> Self {
        Self {
            prefix: format!("/vendor/larakit-{id}/"),
            files,
            cache: Mutex::default(),
        }
    }

    fn small(&self, name: &str, plain: &[u8]) -> Option<Bytes> {
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = cache.get(name) {
            return known.clone();
        }
        let mut out = GzEncoder::new(Vec::new(), Compression::best());
        let small = out
            .write_all(plain)
            .and_then(|()| out.finish())
            .ok()
            .filter(|small| small.len() < plain.len() * 9 / 10)
            .map(Bytes::from);
        cache.insert(name.to_owned(), small.clone());
        small
    }
}

impl Middleware for Zipped {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let name = request.path().strip_prefix(&self.prefix);
        let name = name
            .filter(|n| n.rsplit_once('.').is_some_and(|(_, e)| TEXT.contains(&e)))
            .map(str::to_owned);
        let Some(name) = name else {
            return Ok(next.run(request).await);
        };
        let get = *request.method() == Method::GET;
        let gzip = accepted(&accept(&request), &["gzip"]).is_some();
        let mut response = next.run(request).await;
        vary(&mut response);
        match self.files.get(&name) {
            Some(plain) if get && gzip => {
                replace(response, plain, "gzip", || self.small(&name, plain)).await
            }
            _ => Ok(response),
        }
    }
}

fn accept(request: &Request) -> String {
    let all = request.headers().get_all(header::ACCEPT_ENCODING);
    let all: Vec<&str> = all.iter().filter_map(|v| v.to_str().ok()).collect();
    all.join(",")
}

fn vary(response: &mut Response) {
    let value = HeaderValue::from_static("accept-encoding");
    response.headers_mut().insert(header::VARY, value);
}

/// Puts `small` in place of a response whose whole body is `plain`.
async fn replace(
    response: Response,
    plain: &[u8],
    encoding: &'static str,
    small: impl FnOnce() -> Option<Bytes>,
) -> laravel::Result<Response> {
    if response.status() != StatusCode::OK
        || response.headers().contains_key(header::CONTENT_ENCODING)
    {
        return Ok(response);
    }
    let (mut parts, body) = response.into_http().into_parts();
    let body = to_bytes(body, usize::MAX).await?;
    let small = if body == plain { small() } else { None };
    let Some(small) = small else {
        return Ok(Response::from_http(
            laravel::axum::http::Response::from_parts(parts, Body::from(body)),
        ));
    };
    let headers = &mut parts.headers;
    headers.insert(header::CONTENT_ENCODING, HeaderValue::from_static(encoding));
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(small.len()));
    // Weak, because the plain file has the same tag but other bytes.
    if let Some(tag) = headers.get(header::ETAG).and_then(|v| v.to_str().ok())
        && !tag.starts_with("W/")
        && let Ok(weak) = HeaderValue::try_from(format!("W/{tag}"))
    {
        headers.insert(header::ETAG, weak);
    }
    headers.remove(header::ACCEPT_RANGES);
    Ok(Response::from_http(
        laravel::axum::http::Response::from_parts(parts, Body::from(small)),
    ))
}

/// Sends a compressed copy in place of one of the panel's files. A file that the
/// application replaced in its public directory is sent as it is.
pub(crate) struct Packed;

impl Middleware for Packed {
    async fn handle(&self, request: Request, next: Next) -> laravel::Result<Response> {
        let file = FILES.iter().find(|f| f.path == request.path());
        let get = *request.method() == Method::GET;
        let encoding = accepted(&accept(&request), &["br", "gzip"]);
        let mut response = next.run(request).await;
        let Some(file) = file else {
            return Ok(response);
        };
        vary(&mut response);
        match encoding {
            Some(encoding) if get => {
                let small = if encoding == "br" { file.br } else { file.gzip };
                replace(response, file.plain, encoding, || {
                    Some(Bytes::from_static(small))
                })
                .await
            }
            _ => Ok(response),
        }
    }
}

/// The encoding that an Accept-Encoding header prefers, or `None` for the plain file.
fn accepted(header: &str, offered: &[&str]) -> Option<&'static str> {
    let weight = |name: &str| {
        if !offered.contains(&name) {
            return 0.0;
        }
        header
            .split(',')
            .filter_map(|part| {
                let (coding, params) = part.split_once(';').unwrap_or((part, ""));
                if !coding.trim().eq_ignore_ascii_case(name) {
                    return None;
                }
                let params = params.trim().to_ascii_lowercase();
                Some(
                    params
                        .strip_prefix("q=")
                        .map_or(1.0, |q| q.trim().parse::<f64>().unwrap_or(0.0)),
                )
            })
            .next_back()
            .unwrap_or(0.0)
    };
    let (br, gzip) = (weight("br"), weight("gzip"));
    match () {
        () if br > 0.0 && br >= gzip => Some("br"),
        () if gzip > 0.0 => Some("gzip"),
        () => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn packed_files_match() {
        for file in &FILES {
            let mut gzip = Vec::new();
            flate2::read::GzDecoder::new(file.gzip)
                .read_to_end(&mut gzip)
                .unwrap();
            let mut br = Vec::new();
            brotli_decompressor::BrotliDecompress(&mut &*file.br, &mut br).unwrap();
            assert!(
                gzip == file.plain && br == file.plain,
                "{}: run npm run build",
                file.path
            );
        }
    }
}
