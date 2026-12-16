//! Redaction before anything is written to history (ADR-004, SECURITY.md).

pub const MASK: &str = "***";

/// Header names whose values are always masked.
const SENSITIVE_HEADERS: [&str; 4] = [
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
];

/// Masks known secret values wherever they appear in text.
#[derive(Default)]
pub struct Redactor<'a> {
    secrets: Vec<&'a str>,
}

impl<'a> Redactor<'a> {
    /// `secrets` are the resolved secret values used by the exchange. Very
    /// short values (under 4 characters) are ignored: masking them would
    /// shred unrelated text and they add little protection.
    pub fn new(secrets: &[&'a str]) -> Self {
        let mut secrets: Vec<&str> = secrets.iter().copied().filter(|s| s.len() >= 4).collect();
        // Longest first, so a secret that contains another is masked whole.
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self { secrets }
    }

    pub fn text(&self, input: &str) -> String {
        let mut out = input.to_owned();
        for s in &self.secrets {
            if out.contains(s) {
                out = out.replace(s, MASK);
            }
        }
        out
    }

    /// Masks sensitive header values entirely and secrets inside others.
    pub fn headers(&self, headers: &[(String, String)]) -> Vec<(String, String)> {
        headers
            .iter()
            .map(|(k, v)| {
                let value = if SENSITIVE_HEADERS.contains(&k.to_ascii_lowercase().as_str()) {
                    MASK.to_owned()
                } else {
                    self.text(v)
                };
                (k.clone(), value)
            })
            .collect()
    }

    /// Masks secrets in a body preview when it is UTF-8 text; binary
    /// previews are dropped if they could contain a secret.
    pub fn preview(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        match std::str::from_utf8(bytes) {
            Ok(s) => Some(self.text(s).into_bytes()),
            Err(_) if self.secrets.is_empty() => Some(bytes.to_vec()),
            Err(_) => {
                let hit = self
                    .secrets
                    .iter()
                    .any(|s| bytes.windows(s.len()).any(|w| w == s.as_bytes()));
                (!hit).then(|| bytes.to_vec())
            }
        }
    }
}
