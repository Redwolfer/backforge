//! Variables and `{{name}}` resolution.
//!
//! Scope order, narrowest first (the first match wins): local (runtime
//! overrides), environment, folders from the nearest to the outermost,
//! collection, global. Disabled variables are ignored.
//!
//! Names starting with `$` are reserved (dynamic values, `$res.*` in bridge
//! checks) and are left untouched here.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::id::SecretId;

fn yes() -> bool {
    true
}

/// A variable value: plain text (may reference other variables) or a vault
/// secret. Serialized as `"value": "..."` or `"secret": "<id>"`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum VarValue {
    Secret { secret: SecretId },
    Plain { value: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Variable {
    pub key: String,
    #[serde(flatten)]
    pub value: VarValue,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl Variable {
    pub fn plain(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: VarValue::Plain {
                value: value.into(),
            },
            enabled: true,
            description: String::new(),
        }
    }

    pub fn secret(key: impl Into<String>, id: SecretId) -> Self {
        Self {
            key: key.into(),
            value: VarValue::Secret { secret: id },
            enabled: true,
            description: String::new(),
        }
    }

    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }
}

/// Which scope a variable came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Local,
    Environment,
    Folder,
    Collection,
    Global,
}

/// The variables visible to one request, narrowest scope first.
#[derive(Clone, Debug, Default)]
pub struct VariableSet<'a> {
    layers: Vec<(Scope, &'a [Variable])>,
}

impl<'a> VariableSet<'a> {
    pub fn new() -> Self {
        Self { layers: Vec::new() }
    }

    /// Builds the standard scope stack. `folders` goes from the nearest
    /// folder to the outermost one.
    pub fn for_request(
        local: &'a [Variable],
        environment: Option<&'a [Variable]>,
        folders: &[&'a [Variable]],
        collection: &'a [Variable],
        global: &'a [Variable],
    ) -> Self {
        let mut set = Self::new().with(Scope::Local, local);
        if let Some(env) = environment {
            set = set.with(Scope::Environment, env);
        }
        for f in folders {
            set = set.with(Scope::Folder, f);
        }
        set.with(Scope::Collection, collection)
            .with(Scope::Global, global)
    }

    /// Adds a layer below (broader than) the existing ones.
    pub fn with(mut self, scope: Scope, vars: &'a [Variable]) -> Self {
        self.layers.push((scope, vars));
        self
    }

    /// The winning enabled variable for `name`, if any.
    pub fn lookup(&self, name: &str) -> Option<(&'a VarValue, Scope)> {
        self.layers.iter().find_map(|(scope, vars)| {
            vars.iter()
                .find(|v| v.enabled && v.key == name)
                .map(|v| (&v.value, *scope))
        })
    }

    /// Every secret id referenced by an enabled variable, deduplicated.
    /// The caller fetches these from the vault before resolving.
    pub fn secret_ids(&self) -> Vec<SecretId> {
        let mut ids: Vec<SecretId> = Vec::new();
        for (_, vars) in &self.layers {
            for v in vars.iter().filter(|v| v.enabled) {
                if let VarValue::Secret { secret } = &v.value
                    && !ids.contains(secret)
                {
                    ids.push(secret.clone());
                }
            }
        }
        ids
    }
}

/// Supplies decrypted secret values during resolution.
pub trait SecretSource {
    fn secret(&self, id: &SecretId) -> Option<&str>;
}

/// No secrets available (every secret reference fails).
pub struct NoSecrets;

impl SecretSource for NoSecrets {
    fn secret(&self, _id: &SecretId) -> Option<&str> {
        None
    }
}

impl SecretSource for HashMap<SecretId, Zeroizing<String>> {
    fn secret(&self, id: &SecretId) -> Option<&str> {
        self.get(id).map(|s| s.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    #[error("variable `{0}` refers to itself")]
    Cycle(String),
    #[error("variables are nested more than {MAX_DEPTH} levels deep")]
    TooDeep,
    #[error("secret for `{0}` is missing from the vault")]
    MissingSecret(String),
}

const MAX_DEPTH: usize = 16;

/// Output of [`resolve`]. `Debug` hides the text when it contains a secret.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Resolution {
    pub text: String,
    /// Names that had no enabled variable; left as `{{name}}` in `text`.
    pub unresolved: Vec<String>,
    /// True when a secret value was inserted.
    pub used_secret: bool,
}

impl fmt::Debug for Resolution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Resolution")
            .field("text", if self.used_secret { &"***" } else { &self.text })
            .field("unresolved", &self.unresolved)
            .field("used_secret", &self.used_secret)
            .finish()
    }
}

/// Replaces every `{{name}}` in `input`. Plain values are resolved
/// recursively; secret values are inserted as they are. Unknown names stay
/// in the text and are listed in `unresolved`.
pub fn resolve(
    input: &str,
    vars: &VariableSet<'_>,
    secrets: &dyn SecretSource,
) -> Result<Resolution, ResolveError> {
    let mut out = Resolution {
        text: String::with_capacity(input.len()),
        ..Default::default()
    };
    let mut stack = Vec::new();
    expand(input, vars, secrets, &mut stack, &mut out)?;
    Ok(out)
}

fn expand(
    input: &str,
    vars: &VariableSet<'_>,
    secrets: &dyn SecretSource,
    stack: &mut Vec<String>,
    out: &mut Resolution,
) -> Result<(), ResolveError> {
    if stack.len() > MAX_DEPTH {
        return Err(ResolveError::TooDeep);
    }
    let mut rest = input;
    while let Some(start) = rest.find("{{") {
        out.text.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            // Unclosed: keep the remainder literally.
            out.text.push_str(&rest[start..]);
            return Ok(());
        };
        let raw = &after[..end];
        let literal = &rest[start..start + 2 + end + 2];
        rest = &after[end + 2..];

        let name = raw.trim();
        if name.is_empty() || name.contains("{{") || name.starts_with('$') {
            out.text.push_str(literal);
            continue;
        }
        match vars.lookup(name) {
            None => {
                out.text.push_str(literal);
                if !out.unresolved.iter().any(|n| n == name) {
                    out.unresolved.push(name.to_owned());
                }
            }
            Some((VarValue::Plain { value }, _)) => {
                if stack.iter().any(|n| n == name) {
                    return Err(ResolveError::Cycle(name.to_owned()));
                }
                stack.push(name.to_owned());
                expand(value, vars, secrets, stack, out)?;
                stack.pop();
            }
            Some((VarValue::Secret { secret }, _)) => {
                let value = secrets
                    .secret(secret)
                    .ok_or_else(|| ResolveError::MissingSecret(name.to_owned()))?;
                out.text.push_str(value);
                out.used_secret = true;
            }
        }
    }
    out.text.push_str(rest);
    Ok(())
}
