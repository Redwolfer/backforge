//! Reusable editors: key-value rows, variables, auth, secret fields, and a
//! line-virtualized text viewer.

use std::collections::HashMap;

use bf_core::{ApiKeyLocation, Auth, KeyValue, SecretId, SecretValue, VarValue, Variable};
use eframe::egui::{self, RichText, TextEdit};
use zeroize::Zeroizing;

/// The user asked to put a typed value into the vault.
pub struct StoreRequest {
    /// Replace this secret instead of adding a new one.
    pub existing: Option<SecretId>,
    pub value: Zeroizing<String>,
}

/// Enabled / key / value rows with add and remove. Returns true if changed.
pub fn kv_table(ui: &mut egui::Ui, id_salt: &str, rows: &mut Vec<KeyValue>) -> bool {
    let mut changed = false;
    let mut remove = None;
    let value_w = (ui.available_width() - 260.0).max(140.0);
    egui::Grid::new(id_salt)
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for (i, row) in rows.iter_mut().enumerate() {
                changed |= ui.checkbox(&mut row.enabled, "").changed();
                changed |= ui
                    .add(
                        TextEdit::singleline(&mut row.key)
                            .desired_width(180.0)
                            .min_size(egui::vec2(180.0, 0.0))
                            .hint_text("key"),
                    )
                    .changed();
                changed |= ui
                    .add(
                        TextEdit::singleline(&mut row.value)
                            .desired_width(value_w)
                            .min_size(egui::vec2(value_w, 0.0))
                            .hint_text("value"),
                    )
                    .changed();
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        rows.remove(i);
        changed = true;
    }
    if ui.small_button("+ Add").clicked() {
        rows.push(KeyValue::new("", ""));
        changed = true;
    }
    changed
}

/// Edits a field that is either text or a vault reference. `buf` holds a
/// replacement value while the user types it.
pub fn secret_value(
    ui: &mut egui::Ui,
    value: &mut SecretValue,
    buf: &mut Option<Zeroizing<String>>,
    vault_ready: bool,
) -> Option<StoreRequest> {
    let mut out = None;
    match value {
        SecretValue::Plain(text) => {
            ui.horizontal(|ui| {
                // Mask typed values; variables like {{token}} stay readable.
                let masked = !text.contains("{{");
                ui.add(
                    TextEdit::singleline(text)
                        .password(masked)
                        .desired_width(260.0)
                        .min_size(egui::vec2(260.0, 0.0))
                        .hint_text("value or {{variable}}"),
                );
                let can_store = vault_ready && !text.is_empty() && !text.contains("{{");
                let r = ui
                    .add_enabled(can_store, egui::Button::new("Store in vault"))
                    .on_hover_text("Encrypt this value; the request file keeps only a reference")
                    .on_disabled_hover_text(if vault_ready {
                        "Type a value first ({{variables}} are not stored)"
                    } else {
                        "Unlock or set up the vault first"
                    });
                if r.clicked() {
                    out = Some(StoreRequest {
                        existing: None,
                        value: Zeroizing::new(std::mem::take(text)),
                    });
                }
            });
        }
        SecretValue::Ref { secret } => {
            let mut make_plain = false;
            ui.horizontal(|ui| match buf {
                None => {
                    ui.label(RichText::new("•••••• (in vault)").weak());
                    if ui
                        .add_enabled(vault_ready, egui::Button::new("Change"))
                        .clicked()
                    {
                        *buf = Some(Zeroizing::new(String::new()));
                    }
                    if ui
                        .button("Use text")
                        .on_hover_text("Stop using the vault value for this field")
                        .clicked()
                    {
                        make_plain = true;
                    }
                }
                Some(new_value) => {
                    ui.add(
                        TextEdit::singleline(&mut **new_value)
                            .password(true)
                            .desired_width(220.0)
                            .min_size(egui::vec2(220.0, 0.0))
                            .hint_text("new value"),
                    );
                    if ui
                        .add_enabled(!new_value.is_empty(), egui::Button::new("Save"))
                        .clicked()
                    {
                        out = Some(StoreRequest {
                            existing: Some(secret.clone()),
                            value: std::mem::take(new_value),
                        });
                    }
                    if ui.button("Cancel").clicked() || out.is_some() {
                        *buf = None;
                    }
                }
            });
            if make_plain {
                *value = SecretValue::Plain(String::new());
            }
        }
    }
    out
}

/// Points the secret field of `auth` at a stored secret.
pub fn set_auth_secret(auth: &mut Auth, id: SecretId) {
    let field = match auth {
        Auth::Basic { password, .. } => password,
        Auth::Bearer { token } => token,
        Auth::ApiKey { value, .. } => value,
        Auth::Inherit | Auth::None => return,
    };
    *field = SecretValue::Ref { secret: id };
}

const AUTH_KINDS: [&str; 5] = [
    "Inherit from parent",
    "No auth",
    "Basic",
    "Bearer token",
    "API key",
];

fn auth_kind(a: &Auth) -> usize {
    match a {
        Auth::Inherit => 0,
        Auth::None => 1,
        Auth::Basic { .. } => 2,
        Auth::Bearer { .. } => 3,
        Auth::ApiKey { .. } => 4,
    }
}

/// Auth type and fields. A collection has nothing to inherit from, so
/// `allow_inherit` is false there.
pub fn auth_editor(
    ui: &mut egui::Ui,
    id_salt: &str,
    auth: &mut Auth,
    allow_inherit: bool,
    buf: &mut Option<Zeroizing<String>>,
    vault_ready: bool,
) -> Option<StoreRequest> {
    let mut kind = auth_kind(auth);
    egui::ComboBox::from_id_salt(id_salt)
        .selected_text(AUTH_KINDS[kind])
        .show_ui(ui, |ui| {
            for (i, name) in AUTH_KINDS.iter().enumerate() {
                if i == 0 && !allow_inherit {
                    continue;
                }
                ui.selectable_value(&mut kind, i, *name);
            }
        });
    if kind != auth_kind(auth) {
        *buf = None;
        *auth = match kind {
            0 => Auth::Inherit,
            1 => Auth::None,
            2 => Auth::Basic {
                username: String::new(),
                password: SecretValue::default(),
            },
            3 => Auth::Bearer {
                token: SecretValue::default(),
            },
            _ => Auth::ApiKey {
                key: "X-API-Key".into(),
                value: SecretValue::default(),
                location: ApiKeyLocation::Header,
            },
        };
    }
    ui.add_space(4.0);
    let mut out = None;
    egui::Grid::new(format!("{id_salt}-fields"))
        .num_columns(2)
        .show(ui, |ui| match auth {
            Auth::Inherit => {
                ui.weak("Uses the auth of the nearest folder or collection that sets one.");
                ui.end_row();
            }
            Auth::None => {
                ui.weak("No auth header is sent.");
                ui.end_row();
            }
            Auth::Basic { username, password } => {
                ui.label("Username");
                ui.add(
                    TextEdit::singleline(username)
                        .desired_width(260.0)
                        .min_size(egui::vec2(260.0, 0.0)),
                );
                ui.end_row();
                ui.label("Password");
                out = secret_value(ui, password, buf, vault_ready);
                ui.end_row();
            }
            Auth::Bearer { token } => {
                ui.label("Token");
                out = secret_value(ui, token, buf, vault_ready);
                ui.end_row();
            }
            Auth::ApiKey {
                key,
                value,
                location,
            } => {
                ui.label("Key");
                ui.add(
                    TextEdit::singleline(key)
                        .desired_width(260.0)
                        .min_size(egui::vec2(260.0, 0.0)),
                );
                ui.end_row();
                ui.label("Value");
                out = secret_value(ui, value, buf, vault_ready);
                ui.end_row();
                ui.label("Add to");
                ui.horizontal(|ui| {
                    ui.radio_value(location, ApiKeyLocation::Header, "Header");
                    ui.radio_value(location, ApiKeyLocation::Query, "Query params");
                });
                ui.end_row();
            }
        });
    out
}

/// Variables with a per-row "secret" switch. Returns store requests by row.
pub fn variables_table(
    ui: &mut egui::Ui,
    id_salt: &str,
    vars: &mut Vec<Variable>,
    bufs: &mut HashMap<usize, Zeroizing<String>>,
    vault_ready: bool,
) -> Vec<(usize, StoreRequest)> {
    let mut out = Vec::new();
    let mut remove = None;
    egui::Grid::new(id_salt)
        .num_columns(5)
        .striped(true)
        .show(ui, |ui| {
            ui.label("");
            ui.strong("Variable");
            ui.strong("Value");
            ui.strong("");
            ui.label("");
            ui.end_row();
            for (i, var) in vars.iter_mut().enumerate() {
                ui.checkbox(&mut var.enabled, "");
                ui.add(
                    TextEdit::singleline(&mut var.key)
                        .desired_width(160.0)
                        .min_size(egui::vec2(160.0, 0.0)),
                );
                let mut to_plain = false;
                let mut drop_buf = false;
                match &mut var.value {
                    VarValue::Plain { value } => {
                        ui.add(
                            TextEdit::singleline(value)
                                .desired_width(240.0)
                                .min_size(egui::vec2(240.0, 0.0)),
                        );
                        let can = vault_ready && !value.is_empty();
                        if ui
                            .add_enabled(can, egui::Button::new("Make secret"))
                            .on_hover_text("Move the value into the encrypted vault")
                            .on_disabled_hover_text(if vault_ready {
                                "Type a value first"
                            } else {
                                "Unlock or set up the vault first"
                            })
                            .clicked()
                        {
                            out.push((
                                i,
                                StoreRequest {
                                    existing: None,
                                    value: Zeroizing::new(std::mem::take(value)),
                                },
                            ));
                        }
                    }
                    VarValue::Secret { secret } => match bufs.get_mut(&i) {
                        None => {
                            ui.label(RichText::new("•••••• (in vault)").weak());
                            ui.horizontal(|ui| {
                                if ui
                                    .add_enabled(vault_ready, egui::Button::new("Change"))
                                    .clicked()
                                {
                                    bufs.insert(i, Zeroizing::new(String::new()));
                                }
                                if ui.button("Make plain").clicked() {
                                    to_plain = true;
                                }
                            });
                        }
                        Some(new_value) => {
                            ui.add(
                                TextEdit::singleline(&mut **new_value)
                                    .password(true)
                                    .desired_width(240.0)
                                    .min_size(egui::vec2(240.0, 0.0))
                                    .hint_text("new value"),
                            );
                            ui.horizontal(|ui| {
                                let mut done = false;
                                if ui
                                    .add_enabled(!new_value.is_empty(), egui::Button::new("Save"))
                                    .clicked()
                                {
                                    out.push((
                                        i,
                                        StoreRequest {
                                            existing: Some(secret.clone()),
                                            value: std::mem::take(new_value),
                                        },
                                    ));
                                    done = true;
                                }
                                if ui.button("Cancel").clicked() || done {
                                    drop_buf = true;
                                }
                            });
                        }
                    },
                }
                if drop_buf {
                    bufs.remove(&i);
                }
                if to_plain {
                    var.value = VarValue::Plain {
                        value: String::new(),
                    };
                }
                if ui.small_button("×").on_hover_text("Remove").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        vars.remove(i);
        bufs.clear();
    }
    if ui.small_button("+ Add variable").clicked() {
        vars.push(Variable::plain("", ""));
    }
    out
}

/// Text split into lines once; only visible lines are laid out, so a
/// multi-megabyte body scrolls without lag or a big layout cache.
pub struct TextLines {
    text: String,
    lines: Vec<(usize, usize)>,
}

/// Longest line part drawn; the rest of a minified line is cut.
const MAX_LINE_CHARS: usize = 2_000;

impl TextLines {
    pub fn new(text: String) -> Self {
        let mut lines = Vec::new();
        let mut start = 0;
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                let end = if i > start && text.as_bytes()[i - 1] == b'\r' {
                    i - 1
                } else {
                    i
                };
                lines.push((start, end));
                start = i + 1;
            }
        }
        if start < text.len() || lines.is_empty() {
            lines.push((start, text.len()));
        }
        Self { text, lines }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn show(&self, ui: &mut egui::Ui, id_salt: &str) {
        let row_h = ui.text_style_height(&egui::TextStyle::Monospace);
        egui::ScrollArea::both()
            .id_salt(id_salt)
            .auto_shrink(false)
            .show_rows(ui, row_h, self.lines.len(), |ui, range| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                for i in range {
                    let (a, b) = self.lines[i];
                    let line = &self.text[a..b];
                    let shown = match line.char_indices().nth(MAX_LINE_CHARS) {
                        Some((cut, _)) => format!("{} …", &line[..cut]),
                        None => line.to_owned(),
                    };
                    ui.label(RichText::new(shown).monospace());
                }
            });
    }
}

pub fn human_bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = n as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[unit])
    }
}

pub fn status_color(status: u16) -> egui::Color32 {
    match status {
        200..=299 => egui::Color32::from_rgb(80, 180, 90),
        300..=399 => egui::Color32::from_rgb(90, 150, 220),
        400..=499 => egui::Color32::from_rgb(230, 150, 50),
        _ => egui::Color32::from_rgb(220, 70, 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_lines_with_crlf_and_trailing_text() {
        let t = TextLines::new("a\r\nbb\n\nccc".into());
        let lines: Vec<&str> = t.lines.iter().map(|&(a, b)| &t.text[a..b]).collect();
        assert_eq!(lines, ["a", "bb", "", "ccc"]);
        assert_eq!(TextLines::new(String::new()).lines.len(), 1);
    }

    #[test]
    fn formats_sizes() {
        assert_eq!(human_bytes(512), "512 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(64 * 1024 * 1024), "64.0 MB");
    }
}
