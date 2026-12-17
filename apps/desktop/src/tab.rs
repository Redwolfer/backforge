//! A request tab: the edited request, its response, and their views.

use bf_app::{JobId, RequestInfo, ResponseBody, ResponseHead, TabId};
use bf_core::{Body, FormPart, FormRow, KeyValue, RawLanguage, Request, SecretId};
use eframe::egui::{self, RichText, TextEdit};
use zeroize::Zeroizing;

use crate::app::{Action, SecretTarget};
use crate::widgets::{self, TextLines, human_bytes, status_color};

/// Pretty-printing larger JSON would cost a second large copy.
const PRETTY_LIMIT: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Params,
    Headers,
    Body,
    Auth,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ResponseView {
    Pretty,
    Raw,
    Headers,
    Sent,
}

#[derive(Default)]
pub enum Phase {
    #[default]
    Idle,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Default)]
pub struct ResponseState {
    pub phase: Phase,
    pub unresolved: Vec<String>,
    pub sent: Option<RequestInfo>,
    pub head: Option<ResponseHead>,
    pub progress: u64,
    /// Sizes, timing, spill file. Its preview was moved into `raw`.
    pub body: Option<ResponseBody>,
    pub raw: Option<TextLines>,
    pub pretty: Option<TextLines>,
}

impl ResponseState {
    pub fn finish(&mut self, mut body: ResponseBody) {
        let preview = std::mem::take(&mut body.preview);
        let text = String::from_utf8(preview)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
        self.pretty = pretty_json(&text, self.head.as_ref()).map(TextLines::new);
        self.raw = Some(TextLines::new(text));
        self.body = Some(body);
        self.phase = Phase::Done;
    }
}

fn pretty_json(text: &str, head: Option<&ResponseHead>) -> Option<String> {
    if text.len() > PRETTY_LIMIT {
        return None;
    }
    let declared = head.is_some_and(|h| {
        h.headers
            .iter()
            .any(|(k, v)| k == "content-type" && v.contains("json"))
    });
    let looks = matches!(text.trim_start().as_bytes().first(), Some(b'{' | b'['));
    if !declared && !looks {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

pub struct RequestTab {
    pub id: TabId,
    pub request: Request,
    /// The version on disk, when the request belongs to the workspace.
    pub saved: Option<Request>,
    /// A save was sent; the next workspace reload confirms it.
    pub save_pending: bool,
    pub section: Section,
    pub view: ResponseView,
    pub auth_buf: Option<Zeroizing<String>>,
    pub response: ResponseState,
    pub job: Option<JobId>,
}

impl RequestTab {
    pub fn new(id: TabId, request: Request, saved: Option<Request>) -> Self {
        Self {
            id,
            request,
            saved,
            save_pending: false,
            section: Section::Params,
            view: ResponseView::Pretty,
            auth_buf: None,
            response: ResponseState::default(),
            job: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.saved.as_ref().is_some_and(|s| s != &self.request)
    }

    pub fn title(&self) -> String {
        let name = if self.request.name.is_empty() {
            "Untitled"
        } else {
            &self.request.name
        };
        format!(
            "{} {name}{}",
            self.request.method,
            if self.is_dirty() { " •" } else { "" }
        )
    }
}

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// The request half of a tab.
pub fn request_editor(
    ui: &mut egui::Ui,
    tab: &mut RequestTab,
    vault_ready: bool,
    actions: &mut Vec<Action>,
) {
    let id = tab.id;
    let running = tab.job.is_some();
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt(("method", id.0))
            .width(90.0)
            .selected_text(RichText::new(&tab.request.method).strong())
            .show_ui(ui, |ui| {
                for m in METHODS {
                    ui.selectable_value(&mut tab.request.method, m.to_owned(), m);
                }
            });
        let buttons_w = 150.0;
        let url = ui.add(
            TextEdit::singleline(&mut tab.request.url)
                .desired_width((ui.available_width() - buttons_w).max(200.0))
                .hint_text("https://api.example.com/items or {{baseUrl}}/items")
                .font(egui::TextStyle::Monospace),
        );
        let enter = url.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if url.changed() && tab.request.url.trim_start().starts_with("curl ") {
            actions.push(Action::ImportCurl {
                tab: Some(id),
                text: std::mem::take(&mut tab.request.url),
            });
        }
        if running {
            if ui.button("Cancel").clicked() {
                actions.push(Action::Cancel(id));
            }
        } else if ui
            .add(egui::Button::new(RichText::new("Send").strong()))
            .on_hover_text("Ctrl+Enter")
            .clicked()
            || enter
        {
            actions.push(Action::Send(id));
        }
        let can_save = tab.saved.is_none() || tab.is_dirty();
        let hint = if tab.saved.is_none() {
            "Save to a collection (Ctrl+S)"
        } else {
            "Ctrl+S"
        };
        if ui
            .add_enabled(can_save, egui::Button::new("Save"))
            .on_hover_text(hint)
            .on_disabled_hover_text("No changes")
            .clicked()
        {
            actions.push(Action::SaveTab(id));
        }
    });
    if tab.saved.is_some() {
        ui.horizontal(|ui| {
            ui.weak("Name");
            ui.add(
                TextEdit::singleline(&mut tab.request.name)
                    .desired_width(260.0)
                    .min_size(egui::vec2(260.0, 0.0)),
            );
        });
    }

    ui.horizontal(|ui| {
        let count = |rows: &[KeyValue]| rows.iter().filter(|r| r.enabled).count();
        let q = count(&tab.request.query);
        let h = count(&tab.request.headers);
        for (s, label) in [
            (Section::Params, format!("Params ({q})")),
            (Section::Headers, format!("Headers ({h})")),
            (Section::Body, "Body".to_owned()),
            (Section::Auth, "Auth".to_owned()),
            (Section::Settings, "Settings".to_owned()),
        ] {
            ui.selectable_value(&mut tab.section, s, label);
        }
    });
    ui.separator();

    egui::ScrollArea::vertical()
        .id_salt(("request", id.0))
        .auto_shrink([false, true])
        .show(ui, |ui| match tab.section {
            Section::Params => {
                widgets::kv_table(ui, &format!("query-{}", id.0), &mut tab.request.query);
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.strong("Path variables");
                    if ui
                        .small_button("Detect from URL")
                        .on_hover_text("Adds a row for every :name segment in the URL")
                        .clicked()
                    {
                        detect_path_variables(&mut tab.request);
                    }
                });
                widgets::kv_table(
                    ui,
                    &format!("path-{}", id.0),
                    &mut tab.request.path_variables,
                );
            }
            Section::Headers => {
                widgets::kv_table(ui, &format!("headers-{}", id.0), &mut tab.request.headers);
                ui.weak(
                    "Automatic headers (host, accept, accept-encoding, content-type, \
                     content-length, cookie) are added on send and listed in the response's \
                     Request view.",
                );
            }
            Section::Body => body_editor(ui, id, &mut tab.request.body),
            Section::Auth => {
                if let Some(store) = widgets::auth_editor(
                    ui,
                    &format!("auth-{}", id.0),
                    &mut tab.request.auth,
                    true,
                    &mut tab.auth_buf,
                    vault_ready,
                ) {
                    actions.push(Action::StoreSecret {
                        target: SecretTarget::TabAuth(id),
                        existing: store.existing,
                        label: format!("{} auth", tab.request.name),
                        value: store.value,
                    });
                }
            }
            Section::Settings => {
                let s = &mut tab.request.settings;
                ui.checkbox(&mut s.follow_redirects, "Follow redirects (up to 10)");
                ui.checkbox(&mut s.verify_tls, "Verify TLS certificates");
                ui.checkbox(
                    &mut s.auto_headers,
                    "Automatic headers (accept-encoding, default content-type) and decompression",
                );
                ui.horizontal(|ui| {
                    ui.label("Timeout");
                    ui.add(
                        egui::DragValue::new(&mut s.timeout_ms)
                            .range(0..=3_600_000)
                            .speed(100.0)
                            .suffix(" ms"),
                    );
                    ui.weak("0 = no timeout");
                });
            }
        });
}

fn detect_path_variables(request: &mut Request) {
    let path = match request.url.find("://") {
        Some(i) => request.url[i + 3..]
            .find('/')
            .map_or("", |j| &request.url[i + 3 + j..]),
        None => &request.url,
    };
    let names: Vec<String> = path
        .split(['/', '?'])
        .filter_map(|seg| seg.strip_prefix(':'))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    for name in names {
        if !request.path_variables.iter().any(|kv| kv.key == name) {
            request.path_variables.push(KeyValue::new(name, ""));
        }
    }
}

const BODY_MODES: [&str; 5] = [
    "none",
    "raw",
    "x-www-form-urlencoded",
    "form-data",
    "binary",
];

fn body_mode(b: &Body) -> usize {
    match b {
        Body::None => 0,
        Body::Raw { .. } => 1,
        Body::Urlencoded { .. } => 2,
        Body::FormData { .. } => 3,
        Body::Binary { .. } => 4,
    }
}

fn body_editor(ui: &mut egui::Ui, id: TabId, body: &mut Body) {
    let mut mode = body_mode(body);
    ui.horizontal(|ui| {
        for (i, name) in BODY_MODES.iter().enumerate() {
            ui.radio_value(&mut mode, i, *name);
        }
    });
    if mode != body_mode(body) {
        *body = match mode {
            0 => Body::None,
            1 => Body::Raw {
                language: RawLanguage::Json,
                raw: String::new(),
            },
            2 => Body::Urlencoded { rows: Vec::new() },
            3 => Body::FormData { rows: Vec::new() },
            _ => Body::Binary { file: None },
        };
    }
    ui.add_space(4.0);
    match body {
        Body::None => {
            ui.weak("This request has no body.");
        }
        Body::Raw { language, raw } => {
            egui::ComboBox::from_id_salt(("lang", id.0))
                .selected_text(format!("{language:?}"))
                .show_ui(ui, |ui| {
                    for l in [
                        RawLanguage::Json,
                        RawLanguage::Text,
                        RawLanguage::Xml,
                        RawLanguage::Html,
                        RawLanguage::Javascript,
                    ] {
                        ui.selectable_value(language, l, format!("{l:?}"));
                    }
                });
            ui.add(
                TextEdit::multiline(raw)
                    .code_editor()
                    .desired_rows(12)
                    .desired_width(f32::INFINITY),
            );
        }
        Body::Urlencoded { rows } => {
            widgets::kv_table(ui, &format!("urlenc-{}", id.0), rows);
        }
        Body::FormData { rows } => form_data_editor(ui, id, rows),
        Body::Binary { file } => {
            let mut path = file.clone().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label("File");
                ui.add(
                    TextEdit::singleline(&mut path)
                        .desired_width(420.0)
                        .min_size(egui::vec2(420.0, 0.0))
                        .hint_text("absolute path, or relative to the workspace folder"),
                );
            });
            *file = (!path.is_empty()).then_some(path);
        }
    }
}

fn form_data_editor(ui: &mut egui::Ui, id: TabId, rows: &mut Vec<FormRow>) {
    let mut remove = None;
    egui::Grid::new(("form", id.0))
        .num_columns(6)
        .striped(true)
        .show(ui, |ui| {
            for (i, row) in rows.iter_mut().enumerate() {
                ui.checkbox(&mut row.enabled, "");
                ui.add(
                    TextEdit::singleline(&mut row.key)
                        .desired_width(140.0)
                        .min_size(egui::vec2(140.0, 0.0))
                        .hint_text("key"),
                );
                let is_file = matches!(row.part, FormPart::File { .. });
                let mut file_mode = is_file;
                egui::ComboBox::from_id_salt(("form-kind", id.0, i))
                    .width(60.0)
                    .selected_text(if is_file { "File" } else { "Text" })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut file_mode, false, "Text");
                        ui.selectable_value(&mut file_mode, true, "File");
                    });
                if file_mode != is_file {
                    row.part = if file_mode {
                        FormPart::File { file: None }
                    } else {
                        FormPart::Text {
                            value: String::new(),
                        }
                    };
                }
                match &mut row.part {
                    FormPart::Text { value } => {
                        ui.add(
                            TextEdit::singleline(value)
                                .desired_width(220.0)
                                .min_size(egui::vec2(220.0, 0.0)),
                        );
                    }
                    FormPart::File { file } => {
                        let mut path = file.clone().unwrap_or_default();
                        ui.add(
                            TextEdit::singleline(&mut path)
                                .desired_width(220.0)
                                .min_size(egui::vec2(220.0, 0.0))
                                .hint_text("file path"),
                        );
                        *file = (!path.is_empty()).then_some(path);
                    }
                }
                let mut ct = row.content_type.clone().unwrap_or_default();
                ui.add(
                    TextEdit::singleline(&mut ct)
                        .desired_width(120.0)
                        .min_size(egui::vec2(120.0, 0.0))
                        .hint_text("content type"),
                );
                row.content_type = (!ct.is_empty()).then_some(ct);
                if ui.small_button("×").clicked() {
                    remove = Some(i);
                }
                ui.end_row();
            }
        });
    if let Some(i) = remove {
        rows.remove(i);
    }
    if ui.small_button("+ Add").clicked() {
        rows.push(FormRow {
            key: String::new(),
            part: FormPart::Text {
                value: String::new(),
            },
            content_type: None,
            enabled: true,
        });
    }
}

/// The response half of a tab.
pub fn response_view(ui: &mut egui::Ui, tab: &mut RequestTab, actions: &mut Vec<Action>) {
    let r = &tab.response;
    ui.horizontal(|ui| match &r.phase {
        Phase::Idle => {
            ui.weak("Send the request to see the response.");
        }
        Phase::Running => {
            ui.spinner();
            match &r.head {
                Some(h) => ui.label(format!(
                    "{} · receiving {}",
                    h.status,
                    human_bytes(r.progress)
                )),
                None => ui.label("Waiting for response…"),
            };
        }
        Phase::Cancelled => {
            ui.colored_label(egui::Color32::GRAY, "Cancelled");
        }
        Phase::Failed(msg) => {
            ui.colored_label(egui::Color32::from_rgb(220, 70, 60), msg);
        }
        Phase::Done => {
            if let (Some(h), Some(b)) = (&r.head, &r.body) {
                ui.label(
                    RichText::new(format!("{} {}", h.status, h.reason.unwrap_or("")))
                        .strong()
                        .color(status_color(h.status)),
                );
                ui.separator();
                ui.label(format!(
                    "{} ms (first byte {} ms)",
                    b.total.as_millis(),
                    h.ttfb.as_millis()
                ));
                ui.separator();
                ui.label(human_bytes(b.body_bytes))
                    .on_hover_text(format!("headers about {}", human_bytes(b.header_bytes)));
                ui.separator();
                ui.weak(h.version);
            }
        }
    });
    if !r.unresolved.is_empty() {
        ui.colored_label(
            egui::Color32::from_rgb(230, 150, 50),
            format!(
                "Unresolved variables (sent as written): {}",
                r.unresolved
                    .iter()
                    .map(|n| format!("{{{{{n}}}}}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        );
    }
    if let Some(b) = &r.body
        && let Some(path) = &b.spill_file
    {
        ui.horizontal(|ui| {
            ui.colored_label(
                egui::Color32::from_rgb(230, 150, 50),
                format!(
                    "Showing the first {} of {}. The full body is in a temp file (deleted when the tab closes).",
                    human_bytes(r.raw.as_ref().map_or(0, |t| t.text().len() as u64)),
                    human_bytes(b.body_bytes)
                ),
            );
            if ui.small_button("Copy file path").clicked() {
                actions.push(Action::CopyText(path.display().to_string()));
            }
        });
    }

    ui.horizontal(|ui| {
        let views = [
            (ResponseView::Pretty, "Pretty"),
            (ResponseView::Raw, "Raw"),
            (ResponseView::Headers, "Headers"),
            (ResponseView::Sent, "Request"),
        ];
        for (v, label) in views {
            if v == ResponseView::Pretty && tab.response.pretty.is_none() {
                continue;
            }
            ui.selectable_value(&mut tab.view, v, label);
        }
        if let Some(raw) = &tab.response.raw
            && ui.small_button("Copy body").clicked()
        {
            actions.push(Action::CopyText(raw.text().to_owned()));
        }
    });
    ui.separator();

    let r = &tab.response;
    let id = tab.id.0;
    let view = match tab.view {
        ResponseView::Pretty if r.pretty.is_none() => ResponseView::Raw,
        v => v,
    };
    match view {
        ResponseView::Pretty => {
            if let Some(t) = &r.pretty {
                t.show(ui, &format!("pretty-{id}"));
            }
        }
        ResponseView::Raw => {
            if let Some(t) = &r.raw {
                t.show(ui, &format!("raw-{id}"));
            }
        }
        ResponseView::Headers => {
            if let Some(h) = &r.head {
                header_grid(ui, &format!("resp-headers-{id}"), &h.headers);
            }
        }
        ResponseView::Sent => {
            if let Some(s) = &r.sent {
                ui.label(RichText::new(format!("{} {}", s.method, s.url)).monospace());
                ui.add_space(4.0);
                header_grid(ui, &format!("sent-headers-{id}"), &s.headers);
                if let Some(body) = &s.body_text {
                    ui.add_space(4.0);
                    ui.strong("Body");
                    ui.label(RichText::new(body).monospace());
                }
            }
        }
    }
}

fn header_grid(ui: &mut egui::Ui, id_salt: &str, headers: &[(String, String)]) {
    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .auto_shrink(false)
        .show(ui, |ui| {
            egui::Grid::new(id_salt)
                .num_columns(2)
                .striped(true)
                .show(ui, |ui| {
                    for (k, v) in headers {
                        ui.label(RichText::new(k).monospace().strong());
                        ui.label(RichText::new(v).monospace());
                        ui.end_row();
                    }
                });
        });
}

/// Target of a secret stored for this tab's auth.
pub fn apply_auth_secret(tab: &mut RequestTab, id: SecretId) {
    widgets::set_auth_secret(&mut tab.request.auth, id);
    tab.auth_buf = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_path_variables_once() {
        let mut r = Request::new("x");
        r.url = "{{base}}/shops/:shop/orders/:id?x=1".into();
        detect_path_variables(&mut r);
        detect_path_variables(&mut r);
        let keys: Vec<&str> = r.path_variables.iter().map(|k| k.key.as_str()).collect();
        assert_eq!(keys, ["shop", "id"]);

        let mut r = Request::new("x");
        r.url = "http://host:8080/a/:b".into();
        detect_path_variables(&mut r);
        assert_eq!(r.path_variables.len(), 1);
    }

    #[test]
    fn pretty_prints_small_json_only() {
        assert!(pretty_json(r#"{"a":1}"#, None).unwrap().contains("\n"));
        assert!(pretty_json("hello", None).is_none());
        assert!(pretty_json("{broken", None).is_none());
    }
}
