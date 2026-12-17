//! Parses a pasted `curl` command into a [`Request`]. The command is split
//! into shell words and never executed. Mapping:
//! `docs/research/api-import-formats.md` (cURL).
//!
//! Credentials (`-u`, an `Authorization: Basic/Bearer` header) become the
//! request's auth, so the UI can move them into the vault before anything
//! is saved.

use crate::request::{Auth, Body, FormPart, FormRow, KeyValue, RawLanguage, Request, SecretValue};

/// The parsed request plus notes about anything that was not imported.
#[derive(Clone, Debug, PartialEq)]
pub struct CurlImport {
    pub request: Request,
    /// Options that were ignored, in order.
    pub ignored: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CurlError {
    #[error("not a curl command (it must start with `curl`)")]
    NotCurl,
    #[error("unbalanced quotes in the command")]
    Unbalanced,
    #[error("option `{0}` needs a value")]
    MissingValue(String),
    #[error("no URL in the command")]
    NoUrl,
}

/// Options that take a value but have no meaning here; their value is
/// skipped so it is not mistaken for the URL.
const IGNORED_WITH_VALUE: &[&str] = &[
    "-o",
    "--output",
    "-w",
    "--write-out",
    "--connect-timeout",
    "--retry",
    "--retry-delay",
    "-x",
    "--proxy",
    "--cacert",
    "--capath",
    "-E",
    "--cert",
    "--key",
    "--resolve",
    "-r",
    "--range",
    "-c",
    "--cookie-jar",
    "-K",
    "--config",
    "-T",
    "--upload-file",
    "--limit-rate",
    "-Y",
    "-y",
    "--interface",
];

/// Short options that take a value (they may be glued: `-XPOST`).
const SHORT_WITH_VALUE: &[char] = &[
    'X', 'H', 'd', 'F', 'u', 'A', 'e', 'b', 'm', 'o', 'w', 'x', 'E', 'r', 'c', 'K', 'T', 'Y', 'y',
];

pub fn parse_curl(input: &str) -> Result<CurlImport, CurlError> {
    let words = split_words(input)?;
    let mut it = words.into_iter().peekable();
    match it.next().as_deref() {
        Some("curl" | "curl.exe") => {}
        _ => return Err(CurlError::NotCurl),
    }

    let mut b = Builder::default();
    while let Some(word) = it.next() {
        if word == "--" {
            b.urls.extend(it.by_ref());
            break;
        }
        if let Some(long) = word.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((n, v)) => (format!("--{n}"), Some(v.to_owned())),
                None => (word.clone(), None),
            };
            let value = |it: &mut std::iter::Peekable<std::vec::IntoIter<String>>| {
                inline
                    .clone()
                    .or_else(|| it.next())
                    .ok_or_else(|| CurlError::MissingValue(name.clone()))
            };
            match name.as_str() {
                "--request" => b.method = Some(value(&mut it)?),
                "--header" => b.header(&value(&mut it)?),
                "--data" | "--data-ascii" | "--data-raw" | "--data-binary" => {
                    let v = value(&mut it)?;
                    b.data(&name, v);
                }
                "--data-urlencode" => b.data_urlencode(value(&mut it)?),
                "--json" => {
                    b.data("--data-raw", value(&mut it)?);
                    b.json = true;
                }
                "--form" | "--form-string" => b.form(&value(&mut it)?, name == "--form-string"),
                "--user" => b.user = Some(value(&mut it)?),
                "--user-agent" => b.headers.push(KeyValue::new("User-Agent", value(&mut it)?)),
                "--referer" => b.headers.push(KeyValue::new("Referer", value(&mut it)?)),
                "--cookie" => b.cookie(value(&mut it)?),
                "--url" => b.urls.push(value(&mut it)?),
                "--max-time" => b.max_time(&value(&mut it)?),
                "--location" | "--location-trusted" => b.follow = true,
                "--insecure" => b.insecure = true,
                "--get" => b.get = true,
                "--head" => b.head = true,
                "--compressed" => {}
                n if IGNORED_WITH_VALUE.contains(&n) => {
                    let _ = value(&mut it)?;
                    b.ignored.push(n.to_owned());
                }
                n => b.ignored.push(n.to_owned()),
            }
            continue;
        }
        if let Some(short) = word.strip_prefix('-')
            && !short.is_empty()
        {
            for (i, c) in short.char_indices() {
                if SHORT_WITH_VALUE.contains(&c) {
                    let glued = &short[i + c.len_utf8()..];
                    let v = if glued.is_empty() {
                        it.next()
                            .ok_or_else(|| CurlError::MissingValue(format!("-{c}")))?
                    } else {
                        glued.to_owned()
                    };
                    b.short_value(c, v);
                    break;
                }
                match c {
                    'L' => b.follow = true,
                    'k' => b.insecure = true,
                    'G' => b.get = true,
                    'I' => b.head = true,
                    's' | 'S' | 'v' | 'i' | 'f' | 'g' | 'N' | '#' | 'q' => {}
                    other => b.ignored.push(format!("-{other}")),
                }
            }
            continue;
        }
        b.urls.push(word);
    }
    b.finish()
}

#[derive(Default)]
struct Builder {
    method: Option<String>,
    urls: Vec<String>,
    headers: Vec<KeyValue>,
    data: Vec<String>,
    data_file: Option<String>,
    urlencoded: Vec<(String, String)>,
    form: Vec<FormRow>,
    json: bool,
    user: Option<String>,
    follow: bool,
    insecure: bool,
    get: bool,
    head: bool,
    timeout_ms: Option<u64>,
    ignored: Vec<String>,
}

impl Builder {
    fn short_value(&mut self, c: char, v: String) {
        match c {
            'X' => self.method = Some(v),
            'H' => self.header(&v),
            'd' => self.data("--data", v),
            'F' => self.form(&v, false),
            'u' => self.user = Some(v),
            'A' => self.headers.push(KeyValue::new("User-Agent", v)),
            'e' => self.headers.push(KeyValue::new("Referer", v)),
            'b' => self.cookie(v),
            'm' => self.max_time(&v),
            other => self.ignored.push(format!("-{other}")),
        }
    }

    fn header(&mut self, h: &str) {
        // `Name;` sends an empty header; `Name:` (no value) removes one.
        if let Some(name) = h.strip_suffix(';')
            && !name.contains(':')
        {
            self.headers.push(KeyValue::new(name.trim(), ""));
            return;
        }
        match h.split_once(':') {
            Some((k, v)) if !v.trim().is_empty() => {
                self.headers.push(KeyValue::new(k.trim(), v.trim()));
            }
            Some(_) => {}
            None => self.ignored.push(format!("header without a colon: {h}")),
        }
    }

    fn data(&mut self, option: &str, v: String) {
        if option != "--data-raw"
            && let Some(path) = v.strip_prefix('@')
        {
            self.data_file = Some(path.to_owned());
            return;
        }
        self.data.push(v);
    }

    fn data_urlencode(&mut self, v: String) {
        // `name=content` encodes content; a bare `content` has no name.
        match v.split_once('=') {
            Some((k, val)) => self.urlencoded.push((k.to_owned(), val.to_owned())),
            None => self.urlencoded.push((String::new(), v)),
        }
    }

    fn form(&mut self, v: &str, literal: bool) {
        let Some((key, rest)) = v.split_once('=') else {
            self.ignored.push("form field without `=`".into());
            return;
        };
        let (value, content_type) = if literal {
            (rest, None)
        } else {
            match rest.split_once(";type=") {
                Some((val, ct)) => (val, Some(ct.to_owned())),
                None => (rest, None),
            }
        };
        let part = match value.strip_prefix('@').filter(|_| !literal) {
            Some(path) => FormPart::File {
                file: Some(path.split(';').next().unwrap_or(path).to_owned()),
            },
            None => FormPart::Text {
                value: value.strip_prefix('<').unwrap_or(value).to_owned(),
            },
        };
        self.form.push(FormRow {
            key: key.to_owned(),
            part,
            content_type,
            enabled: true,
        });
    }

    fn cookie(&mut self, v: String) {
        if v.contains('=') {
            self.headers.push(KeyValue::new("Cookie", v));
        } else {
            self.ignored.push("--cookie file".into());
        }
    }

    fn max_time(&mut self, v: &str) {
        if let Ok(secs) = v.parse::<f64>()
            && secs > 0.0
        {
            self.timeout_ms = Some((secs * 1000.0) as u64);
        }
    }

    fn content_type(&self) -> Option<String> {
        self.headers
            .iter()
            .find(|h| h.key.eq_ignore_ascii_case("content-type"))
            .map(|h| h.value.to_ascii_lowercase())
    }

    fn finish(mut self) -> Result<CurlImport, CurlError> {
        let raw_url = self.urls.first().cloned().ok_or(CurlError::NoUrl)?;
        let mut req = Request::new("");
        let (base, query) = split_query(&raw_url);
        req.url = base;
        req.query = query;

        // Credentials go to auth so the UI can vault them.
        if let Some(user) = self.user.take() {
            let (u, p) = user.split_once(':').unwrap_or((&user, ""));
            req.auth = basic(u, p);
        }
        if let Some(pos) = self
            .headers
            .iter()
            .position(|h| h.key.eq_ignore_ascii_case("authorization"))
        {
            let value = self.headers[pos].value.clone();
            let auth = match value.split_once(' ') {
                Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") => {
                    Some(Auth::Bearer {
                        token: SecretValue::Plain(token.trim().to_owned()),
                    })
                }
                Some((scheme, b64)) if scheme.eq_ignore_ascii_case("basic") => {
                    decode_base64(b64.trim())
                        .and_then(|bytes| String::from_utf8(bytes).ok())
                        .and_then(|s| s.split_once(':').map(|(u, p)| basic(u, p)))
                }
                _ => None,
            };
            if let Some(auth) = auth {
                self.headers.remove(pos);
                req.auth = auth;
            }
        }
        if matches!(req.auth, Auth::Inherit) {
            req.auth = Auth::None;
        }

        let has_body =
            !self.data.is_empty() || self.data_file.is_some() || !self.urlencoded.is_empty();
        let ct = self.content_type();
        if self.get {
            // -G: the data goes into the query string.
            for d in &self.data {
                req.query.extend(parse_pairs(d));
            }
            for (k, v) in &self.urlencoded {
                req.query.push(KeyValue::new(k.clone(), v.clone()));
            }
        } else if !self.form.is_empty() {
            self.headers
                .retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
            req.body = Body::FormData {
                rows: std::mem::take(&mut self.form),
            };
        } else if let Some(file) = self.data_file.take() {
            req.body = Body::Binary { file: Some(file) };
        } else if has_body {
            let joined = self.data.join("&");
            let json = self.json || ct.as_deref().is_some_and(|c| c.contains("json"));
            let form_ct = ct
                .as_deref()
                .is_none_or(|c| c.contains("x-www-form-urlencoded"));
            if !self.urlencoded.is_empty() || (!json && form_ct && looks_like_pairs(&joined)) {
                let mut rows = parse_pairs(&joined);
                rows.extend(
                    self.urlencoded
                        .iter()
                        .map(|(k, v)| KeyValue::new(k.clone(), v.clone())),
                );
                self.headers
                    .retain(|h| !h.key.eq_ignore_ascii_case("content-type"));
                req.body = Body::Urlencoded { rows };
            } else {
                let language = if json {
                    RawLanguage::Json
                } else if ct.as_deref().is_some_and(|c| c.contains("xml")) {
                    RawLanguage::Xml
                } else {
                    RawLanguage::Text
                };
                // curl sends -d as a form unless told otherwise.
                if ct.is_none() && !json {
                    self.headers.push(KeyValue::new(
                        "Content-Type",
                        "application/x-www-form-urlencoded",
                    ));
                }
                req.body = Body::Raw {
                    language,
                    raw: joined,
                };
            }
        }
        if self.json
            && !self
                .headers
                .iter()
                .any(|h| h.key.eq_ignore_ascii_case("content-type"))
        {
            self.headers
                .push(KeyValue::new("Content-Type", "application/json"));
        }

        req.method = match (&self.method, self.head) {
            (Some(m), _) => m.to_ascii_uppercase(),
            (None, true) => "HEAD".into(),
            (None, false) if self.get => "GET".into(),
            (None, false) if has_body || !matches!(req.body, Body::None) => "POST".into(),
            _ => "GET".into(),
        };
        req.headers = self.headers;
        if self.follow {
            req.settings.follow_redirects = true;
        }
        if self.insecure {
            req.settings.verify_tls = false;
        }
        if let Some(t) = self.timeout_ms {
            req.settings.timeout_ms = t;
        }
        req.name = request_name(&req.method, &req.url);
        Ok(CurlImport {
            request: req,
            ignored: self.ignored,
        })
    }
}

fn basic(user: &str, password: &str) -> Auth {
    Auth::Basic {
        username: user.to_owned(),
        password: SecretValue::Plain(password.to_owned()),
    }
}

fn request_name(method: &str, url: &str) -> String {
    let path = url.split_once("://").map_or(url, |(_, rest)| rest);
    let last = path
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(path);
    format!("{method} {last}")
}

fn split_query(url: &str) -> (String, Vec<KeyValue>) {
    let url = url.split('#').next().unwrap_or(url);
    match url.split_once('?') {
        Some((base, q)) => (base.to_owned(), parse_pairs(q)),
        None => (url.to_owned(), Vec::new()),
    }
}

/// `a=1&b&c=x y`: every part is `key=value` or a bare key, keys have no
/// spaces, and the text is not JSON or XML.
fn looks_like_pairs(s: &str) -> bool {
    !s.is_empty()
        && !s.trim_start().starts_with(['{', '[', '<'])
        && s.split('&').all(|p| {
            let key = p.split_once('=').map_or(p, |(k, _)| k);
            !key.is_empty() && !key.contains(char::is_whitespace)
        })
}

fn parse_pairs(s: &str) -> Vec<KeyValue> {
    s.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            KeyValue::new(percent_decode(k), percent_decode(v))
        })
        .collect()
}

/// `application/x-www-form-urlencoded` decoding; invalid escapes stay as
/// written.
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn decode_base64(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    }
    let clean: Vec<u8> = s.bytes().filter(|&c| c != b'=').collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        let keep = match chunk.len() {
            4 => 3,
            3 => 2,
            2 => 1,
            _ => return None,
        };
        out.extend_from_slice(&bytes[..keep]);
    }
    Some(out)
}

/// Splits a command into words like a POSIX shell (quotes, backslash
/// escapes, line continuations). Commands copied for Windows `cmd`
/// (`^` escapes) and PowerShell (backtick continuations) also work.
fn split_words(input: &str) -> Result<Vec<String>, CurlError> {
    if input.contains("^\"") || input.contains("^\n") || input.contains("^\r\n") {
        return split_cmd(input);
    }
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('\n') => {}
                Some('\r') => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                }
                Some(n) => {
                    cur.push(n);
                    in_word = true;
                }
                None => {}
            },
            '`' if matches!(chars.peek(), Some('\n' | '\r')) => {
                while matches!(chars.peek(), Some('\n' | '\r')) {
                    chars.next();
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(ch) => cur.push(ch),
                        None => return Err(CurlError::Unbalanced),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some('\\') => match chars.next() {
                            Some(n @ ('"' | '\\' | '$' | '`')) => cur.push(n),
                            Some('\n') => {}
                            Some(n) => {
                                cur.push('\\');
                                cur.push(n);
                            }
                            None => return Err(CurlError::Unbalanced),
                        },
                        Some(ch) => cur.push(ch),
                        None => return Err(CurlError::Unbalanced),
                    }
                }
            }
            '$' if chars.peek() == Some(&'\'') => {
                // ANSI-C quoting: $'...\n...'
                chars.next();
                in_word = true;
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some('\\') => match chars.next() {
                            Some('n') => cur.push('\n'),
                            Some('t') => cur.push('\t'),
                            Some('r') => cur.push('\r'),
                            Some(n) => cur.push(n),
                            None => return Err(CurlError::Unbalanced),
                        },
                        Some(ch) => cur.push(ch),
                        None => return Err(CurlError::Unbalanced),
                    }
                }
            }
            c if c.is_whitespace() => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if in_word {
        words.push(cur);
    }
    Ok(words)
}

/// `cmd.exe` copy: drop `^` escapes and `^` line continuations, then
/// split like the Windows C runtime (double quotes group, `\"` is a quote).
fn split_cmd(input: &str) -> Result<Vec<String>, CurlError> {
    let mut plain = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '^' {
            match chars.next() {
                Some('\r') => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                }
                Some('\n') | None => {}
                Some(n) => plain.push(n),
            }
        } else {
            plain.push(c);
        }
    }
    let mut words = Vec::new();
    let mut cur = String::new();
    let (mut in_word, mut quoted) = (false, false);
    let mut chars = plain.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' if chars.peek() == Some(&'"') => {
                chars.next();
                cur.push('"');
                in_word = true;
            }
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    words.push(std::mem::take(&mut cur));
                    in_word = false;
                }
            }
            c => {
                cur.push(c);
                in_word = true;
            }
        }
    }
    if quoted {
        return Err(CurlError::Unbalanced);
    }
    if in_word {
        words.push(cur);
    }
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> Request {
        parse_curl(s).unwrap().request
    }

    fn kv(rows: &[KeyValue]) -> Vec<(&str, &str)> {
        rows.iter()
            .map(|r| (r.key.as_str(), r.value.as_str()))
            .collect()
    }

    #[test]
    fn simple_get_with_query() {
        let r = parse("curl 'https://api.example.test/v1/items?page=2&q=a%20b+c'");
        assert_eq!(r.method, "GET");
        assert_eq!(r.url, "https://api.example.test/v1/items");
        assert_eq!(kv(&r.query), [("page", "2"), ("q", "a b c")]);
        assert_eq!(r.name, "GET items");
        assert_eq!(r.auth, Auth::None);
    }

    #[test]
    fn chrome_bash_post_json() {
        let r = parse(
            "curl 'https://shop.test/api/orders' \\\n  -H 'accept: application/json' \\\n  \
             -H 'content-type: application/json' \\\n  --data-raw '{\"item\":1,\"qty\":2}' \\\n  --compressed",
        );
        assert_eq!(r.method, "POST");
        assert_eq!(r.headers.len(), 2);
        assert_eq!(
            r.body,
            Body::Raw {
                language: RawLanguage::Json,
                raw: r#"{"item":1,"qty":2}"#.into()
            }
        );
    }

    #[test]
    fn windows_cmd_copy() {
        let r = parse(
            "curl ^\"https://shop.test/api/x?a=1^\" ^\r\n  -H ^\"accept: */*^\" ^\r\n  --data-raw ^\"^{^\\^\"k^\\^\":1^}^\"",
        );
        assert_eq!(r.url, "https://shop.test/api/x");
        assert_eq!(kv(&r.query), [("a", "1")]);
        // No content type in the command: curl labels -d data as a form.
        assert_eq!(
            kv(&r.headers),
            [
                ("accept", "*/*"),
                ("Content-Type", "application/x-www-form-urlencoded")
            ]
        );
        assert!(matches!(&r.body, Body::Raw { raw, .. } if raw == r#"{"k":1}"#));
    }

    #[test]
    fn form_data_urlencoded_and_glued_options() {
        let r = parse("curl -XPUT -d name=Ada+L -d 'tag=a%26b' http://h/users/7");
        assert_eq!(r.method, "PUT");
        assert_eq!(
            r.body,
            Body::Urlencoded {
                rows: vec![KeyValue::new("name", "Ada L"), KeyValue::new("tag", "a&b")]
            }
        );
        let r = parse("curl -F 'file=@/tmp/a.png;type=image/png' -F title=hi http://h/up");
        let Body::FormData { rows } = &r.body else {
            panic!("expected form-data")
        };
        assert_eq!(
            rows[0].part,
            FormPart::File {
                file: Some("/tmp/a.png".into())
            }
        );
        assert_eq!(rows[0].content_type.as_deref(), Some("image/png"));
        assert_eq!(rows[1].part, FormPart::Text { value: "hi".into() });
        assert_eq!(r.method, "POST");
    }

    #[test]
    fn data_defaults_to_a_form() {
        let r = parse("curl -d 'name=Ada Lovelace' -d 'tags=a&b' http://h/f");
        assert_eq!(
            r.body,
            Body::Urlencoded {
                rows: vec![
                    KeyValue::new("name", "Ada Lovelace"),
                    KeyValue::new("tags", "a"),
                    KeyValue::new("b", ""),
                ]
            }
        );
        // Free text without a content type: sent as is, labelled like curl.
        let r = parse("curl -d 'hello world' http://h/f");
        assert_eq!(
            r.body,
            Body::Raw {
                language: RawLanguage::Text,
                raw: "hello world".into()
            }
        );
        assert_eq!(
            kv(&r.headers),
            [("Content-Type", "application/x-www-form-urlencoded")]
        );
    }

    #[test]
    fn credentials_become_auth() {
        let r = parse("curl -u ada:s3cret http://h/");
        assert_eq!(r.auth, basic("ada", "s3cret"));
        let r = parse("curl -H 'Authorization: Bearer tok.en' -H 'X-A: 1' http://h/");
        assert_eq!(
            r.auth,
            Auth::Bearer {
                token: SecretValue::Plain("tok.en".into())
            }
        );
        assert_eq!(kv(&r.headers), [("X-A", "1")]);
        // base64("ada:pw")
        let r = parse("curl -H 'authorization: Basic YWRhOnB3' http://h/");
        assert_eq!(r.auth, basic("ada", "pw"));
    }

    #[test]
    fn settings_get_head_and_ignored_options() {
        let r = parse("curl -sSLk -m 2.5 -o out.txt -G -d a=1 --url http://h/s");
        assert!(r.settings.follow_redirects);
        assert!(!r.settings.verify_tls);
        assert_eq!(r.settings.timeout_ms, 2500);
        assert_eq!(r.method, "GET");
        assert_eq!(kv(&r.query), [("a", "1")]);
        assert_eq!(r.url, "http://h/s");
        let imp = parse_curl("curl -I --http2 http://h/").unwrap();
        assert_eq!(imp.request.method, "HEAD");
        assert_eq!(imp.ignored, ["--http2"]);
        let r = parse("curl --data-binary @payload.bin http://h/");
        assert_eq!(
            r.body,
            Body::Binary {
                file: Some("payload.bin".into())
            }
        );
    }

    #[test]
    fn errors() {
        assert_eq!(parse_curl("wget http://h").unwrap_err(), CurlError::NotCurl);
        assert_eq!(
            parse_curl("curl 'http://h").unwrap_err(),
            CurlError::Unbalanced
        );
        assert_eq!(parse_curl("curl -s").unwrap_err(), CurlError::NoUrl);
        assert!(matches!(
            parse_curl("curl http://h -H").unwrap_err(),
            CurlError::MissingValue(_)
        ));
    }

    #[test]
    fn percent_decoding_keeps_bad_escapes() {
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%zz%41"), "%zzA");
        assert_eq!(percent_decode("%E2%9C%93"), "✓");
    }
}
