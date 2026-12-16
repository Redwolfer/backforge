//! Turns a [`ResolvedRequest`] into a `reqwest::Request` plus the
//! [`RequestInfo`] that describes it, then wipes the resolved values.

use std::path::{Path, PathBuf};

use bf_core::{ApiKeyLocation, ResolvedAuth, ResolvedBody, ResolvedFormPart, ResolvedRequest};
use reqwest::header::{
    ACCEPT, ACCEPT_ENCODING, AUTHORIZATION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, HOST, HeaderMap,
    HeaderName, HeaderValue,
};
use reqwest::multipart::{Form, Part};
use url::Url;
use zeroize::Zeroize;

use crate::{Error, MASK, REQUEST_BODY_TEXT_LIMIT, RequestInfo, SendOptions};

/// Client variant needed by a request: these settings are per client in
/// reqwest, so `HttpClient` keeps one client per combination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientKey {
    pub follow_redirects: bool,
    pub verify_tls: bool,
    pub auto_headers: bool,
}

impl ClientKey {
    pub fn index(self) -> usize {
        usize::from(self.follow_redirects)
            | usize::from(self.verify_tls) << 1
            | usize::from(self.auto_headers) << 2
    }
}

/// What the client sends for `accept-encoding` when decompression is on
/// (tower-http's order for gzip, deflate, br).
pub(crate) const AUTO_ACCEPT_ENCODING: &str = "gzip,deflate,br";

pub(crate) struct Prepared {
    pub request: reqwest::Request,
    pub info: RequestInfo,
    /// Name of a query parameter to mask in reported URLs.
    pub masked_param: Option<String>,
}

/// The parts of a request that depend only on the resolved values, before
/// the client is known.
pub(crate) struct Draft {
    pub key: ClientKey,
    method: reqwest::Method,
    url: Url,
    display_url: Url,
    masked_param: Option<String>,
    headers: HeaderMap,
    body: DraftBody,
    body_text: Option<String>,
    auth: ResolvedAuth,
    timeout_ms: u64,
}

impl Draft {
    /// The real URL (with an API key, if any): for the cookie lookup only.
    pub fn url(&self) -> &Url {
        &self.url
    }
}

enum DraftBody {
    None,
    Bytes(String),
    Form(Form),
    File { file: tokio::fs::File, len: u64 },
}

/// First half: everything that can fail before the client is chosen.
/// Consumes the resolved request and wipes the plain values it held.
pub(crate) async fn draft(mut req: ResolvedRequest, opts: &SendOptions) -> Result<Draft, Error> {
    let result = draft_inner(&mut req, opts).await;
    req.zeroize();
    result
}

async fn draft_inner(req: &mut ResolvedRequest, opts: &SendOptions) -> Result<Draft, Error> {
    let method =
        reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|_| Error::InvalidMethod)?;
    let key = ClientKey {
        follow_redirects: req.settings.follow_redirects,
        verify_tls: req.settings.verify_tls,
        auto_headers: req.settings.auto_headers,
    };
    let auto = key.auto_headers;

    let mut url = parse_url(&req.url)?;
    if !req.query.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in &req.query {
            pairs.append_pair(k, v);
        }
    }
    let mut display_url = url.clone();
    let mut masked_param = None;
    if let ResolvedAuth::ApiKey {
        key,
        value,
        location: ApiKeyLocation::Query,
    } = &req.auth
    {
        url.query_pairs_mut().append_pair(key, value);
        display_url.query_pairs_mut().append_pair(key, MASK);
        masked_param = Some(key.clone());
    }

    let mut headers = HeaderMap::new();
    for (k, v) in &req.headers {
        let k = k.trim();
        if k.is_empty() {
            continue;
        }
        let name = HeaderName::from_bytes(k.as_bytes())
            .map_err(|_| Error::InvalidHeaderName(k.to_owned()))?;
        let value =
            HeaderValue::from_str(v).map_err(|_| Error::InvalidHeaderValue(k.to_owned()))?;
        headers.append(name, value);
    }

    // Auth replaces a hand-written header of the same name.
    match &req.auth {
        ResolvedAuth::Basic { .. } | ResolvedAuth::Bearer { .. } => {
            headers.remove(AUTHORIZATION);
        }
        ResolvedAuth::ApiKey {
            key,
            value,
            location: ApiKeyLocation::Header,
        } => {
            let name = HeaderName::from_bytes(key.trim().as_bytes())
                .map_err(|_| Error::InvalidHeaderName(key.clone()))?;
            let mut value =
                HeaderValue::from_str(value).map_err(|_| Error::InvalidHeaderValue(key.clone()))?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        _ => {}
    }

    let has_content_type = headers.contains_key(CONTENT_TYPE);
    let mut body_text = None;
    let body = match std::mem::replace(&mut req.body, ResolvedBody::None) {
        ResolvedBody::None => DraftBody::None,
        ResolvedBody::Raw { content_type, text } => {
            if auto && !has_content_type {
                headers.insert(CONTENT_TYPE, HeaderValue::from_static(content_type));
            }
            body_text = Some(cap_text(&text));
            DraftBody::Bytes(text)
        }
        ResolvedBody::Urlencoded(mut rows) => {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in &rows {
                ser.append_pair(k, v);
            }
            for (k, v) in rows.iter_mut() {
                k.zeroize();
                v.zeroize();
            }
            if auto && !has_content_type {
                headers.insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/x-www-form-urlencoded"),
                );
            }
            let text = ser.finish();
            body_text = Some(cap_text(&text));
            DraftBody::Bytes(text)
        }
        ResolvedBody::FormData(rows) => {
            // The boundary must match the body, so the multipart content
            // type is always ours.
            headers.remove(CONTENT_TYPE);
            let mut form = Form::new();
            for row in rows {
                let part = match row.part {
                    ResolvedFormPart::Text(value) => Part::text(value),
                    ResolvedFormPart::File(None) => continue,
                    ResolvedFormPart::File(Some(path)) => {
                        let path = full_path(&path, opts)?;
                        Part::file(&path)
                            .await
                            .map_err(|source| Error::File { path, source })?
                    }
                };
                let part = match &row.content_type {
                    Some(ct) if !ct.trim().is_empty() => part
                        .mime_str(ct.trim())
                        .map_err(|_| Error::InvalidContentType(row.key.clone()))?,
                    _ => part,
                };
                form = form.part(row.key, part);
            }
            DraftBody::Form(form)
        }
        ResolvedBody::Binary(None) => DraftBody::None,
        ResolvedBody::Binary(Some(path)) => {
            let path = full_path(&path, opts)?;
            let file = tokio::fs::File::open(&path)
                .await
                .map_err(|source| Error::File {
                    path: path.clone(),
                    source,
                })?;
            let len = file
                .metadata()
                .await
                .map_err(|source| Error::File { path, source })?
                .len();
            if auto && !has_content_type {
                headers.insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("application/octet-stream"),
                );
            }
            DraftBody::File { file, len }
        }
    };

    Ok(Draft {
        key,
        method,
        url,
        display_url,
        masked_param,
        headers,
        body,
        body_text,
        auth: std::mem::replace(&mut req.auth, ResolvedAuth::None),
        timeout_ms: req.settings.timeout_ms,
    })
}

/// Second half: builds the request on the chosen client.
pub(crate) fn finish(
    draft: Draft,
    client: &reqwest::Client,
    cookies: Option<HeaderValue>,
) -> Result<Prepared, Error> {
    let Draft {
        key,
        method,
        url,
        display_url,
        masked_param,
        headers,
        body,
        body_text,
        auth,
        timeout_ms,
    } = draft;

    let mut b = client.request(method.clone(), url).headers(headers);
    b = match &auth {
        ResolvedAuth::Basic { username, password } => {
            b.basic_auth(username, Some(password.as_str()))
        }
        ResolvedAuth::Bearer { token } => b.bearer_auth(token.as_str()),
        _ => b,
    };
    drop(auth);
    b = match body {
        DraftBody::None => b,
        DraftBody::Bytes(text) => b.body(text),
        DraftBody::Form(form) => b.multipart(form),
        DraftBody::File { file, len } => b
            .header(CONTENT_LENGTH, len)
            .body(reqwest::Body::from(file)),
    };
    if timeout_ms > 0 {
        b = b.timeout(std::time::Duration::from_millis(timeout_ms));
    }
    let request = b.build().map_err(Error::from_reqwest)?;

    let info = RequestInfo {
        method: method.as_str().to_owned(),
        url: display_url.to_string(),
        headers: sent_headers(&request, key, &display_url, cookies),
        body_text,
    };
    Ok(Prepared {
        request,
        info,
        masked_param,
    })
}

/// Headers as they go out: the request's own, then the ones the client
/// and hyper add when missing. Sensitive values are masked.
fn sent_headers(
    request: &reqwest::Request,
    key: ClientKey,
    url: &Url,
    cookies: Option<HeaderValue>,
) -> Vec<(String, String)> {
    let h = request.headers();
    let mut out = Vec::with_capacity(h.len() + 5);
    if !h.contains_key(HOST)
        && let Some(host) = url.host_str()
    {
        let host = match url.port() {
            Some(p) => format!("{host}:{p}"),
            None => host.to_owned(),
        };
        out.push((HOST.as_str().to_owned(), host));
    }
    for (name, value) in h {
        let v = if value.is_sensitive() {
            MASK.to_owned()
        } else {
            String::from_utf8_lossy(value.as_bytes()).into_owned()
        };
        out.push((name.as_str().to_owned(), v));
    }
    if !h.contains_key(ACCEPT) {
        // reqwest always adds this default; it cannot be turned off.
        out.push((ACCEPT.as_str().to_owned(), "*/*".to_owned()));
    }
    if key.auto_headers && !h.contains_key(ACCEPT_ENCODING) {
        out.push((
            ACCEPT_ENCODING.as_str().to_owned(),
            AUTO_ACCEPT_ENCODING.to_owned(),
        ));
    }
    if !h.contains_key(CONTENT_LENGTH)
        && let Some(len) = request.body().and_then(|b| b.as_bytes()).map(<[u8]>::len)
    {
        out.push((CONTENT_LENGTH.as_str().to_owned(), len.to_string()));
    }
    if let Some(c) = cookies
        && !h.contains_key(COOKIE)
    {
        out.push((
            COOKIE.as_str().to_owned(),
            String::from_utf8_lossy(c.as_bytes()).into_owned(),
        ));
    }
    out
}

/// A URL without a scheme gets `http://`, like typing a host into a
/// browser bar.
fn parse_url(raw: &str) -> Result<Url, Error> {
    let raw = raw.trim();
    let url = if raw.contains("://") {
        Url::parse(raw)
    } else {
        Url::parse(&format!("http://{raw}"))
    }
    .map_err(|e| Error::InvalidUrl(e.to_string()))?;
    match url.scheme() {
        "http" | "https" => Ok(url),
        other => Err(Error::UnsupportedScheme(other.to_owned())),
    }
}

fn full_path(path: &str, opts: &SendOptions) -> Result<PathBuf, Error> {
    let p = Path::new(path);
    if p.is_absolute() {
        return Ok(p.to_owned());
    }
    match &opts.base_dir {
        Some(base) => Ok(base.join(p)),
        None => Err(Error::RelativePath(p.to_owned())),
    }
}

fn cap_text(text: &str) -> String {
    if text.len() <= REQUEST_BODY_TEXT_LIMIT {
        return text.to_owned();
    }
    let mut end = REQUEST_BODY_TEXT_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// Rewrites `url` with every value of the query parameter `name` masked.
pub(crate) fn mask_query_param(url: &Url, name: Option<&str>) -> String {
    let Some(name) = name else {
        return url.to_string();
    };
    if !url.query_pairs().any(|(k, _)| k == name) {
        return url.to_string();
    }
    let pairs: Vec<(String, String)> = url
        .query_pairs()
        .map(|(k, v)| {
            let v = if k == name {
                MASK.into()
            } else {
                v.into_owned()
            };
            (k.into_owned(), v)
        })
        .collect();
    let mut out = url.clone();
    out.query_pairs_mut().clear().extend_pairs(pairs);
    out.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_without_scheme_gets_http() {
        assert_eq!(
            parse_url("localhost:8080/a").unwrap().as_str(),
            "http://localhost:8080/a"
        );
        assert!(matches!(
            parse_url("ftp://x/"),
            Err(Error::UnsupportedScheme(_))
        ));
    }

    #[test]
    fn masks_query_param() {
        let u = Url::parse("http://h/p?a=1&key=s3cret&key=again").unwrap();
        assert_eq!(
            mask_query_param(&u, Some("key")),
            "http://h/p?a=1&key=***&key=***"
        );
        assert_eq!(mask_query_param(&u, None), u.as_str());
    }

    #[test]
    fn client_keys_are_distinct() {
        let mut seen = std::collections::HashSet::new();
        for i in 0..8 {
            let k = ClientKey {
                follow_redirects: i & 1 != 0,
                verify_tls: i & 2 != 0,
                auto_headers: i & 4 != 0,
            };
            assert!(seen.insert(k.index()));
            assert!(k.index() < 8);
        }
    }
}
