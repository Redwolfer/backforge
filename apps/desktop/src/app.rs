//! Top-level app state: drains backend events each frame, draws the
//! layout, and turns UI actions into backend commands. No I/O here.

use std::collections::HashMap;

use bf_app::{
    Backend, Command, ContainerNode, ContainerRef, Event, HttpEvent, HttpHistoryRow, KeySource,
    Node, RequestNode, SaveItem, SecretKind, SendRequest, TabId, VaultStatus, Workspace,
    WorkspaceRef,
};
use bf_core::{Container, Id, Request, SecretId};
use eframe::egui::{self, RichText, TextEdit};
use zeroize::Zeroizing;

use crate::editors::{ContainerEditor, EnvEditor};
use crate::tab::{self, Phase, RequestTab, ResponseState};

/// Where a secret being stored belongs once the vault returns its id.
#[derive(Clone, Copy, Debug)]
pub enum SecretTarget {
    TabAuth(TabId),
    EnvVar(usize),
    ContainerAuth,
    ContainerVar(usize),
}

/// What the views ask for; handled after drawing.
pub enum Action {
    Send(TabId),
    Cancel(TabId),
    SaveTab(TabId),
    Save(Box<SaveItem>),
    StoreSecret {
        target: SecretTarget,
        existing: Option<SecretId>,
        label: String,
        value: Zeroizing<String>,
    },
    CopyText(String),
    Confirm {
        text: String,
        item: Box<SaveItem>,
    },
    OpenRequest(Id),
    OpenHistory(usize),
    NewTab,
    CloseTab(TabId),
    EditContainer(ContainerRef),
    NewItem(NewKind),
    OpenEnvironments,
    /// Parse a curl command into `tab` (replacing its request) or a new tab.
    ImportCurl {
        tab: Option<TabId>,
        text: String,
    },
    OpenCurlDialog,
}

#[derive(Clone)]
pub enum NewKind {
    Collection,
    Folder(ContainerRef),
    Request(ContainerRef),
}

enum Dialog {
    Workspace {
        path: String,
        name: String,
    },
    NewName {
        kind: NewKind,
        name: String,
    },
    Confirm {
        text: String,
        item: Box<SaveItem>,
    },
    DiscardTab(TabId),
    Curl {
        text: String,
        error: Option<String>,
    },
    ImportPostman {
        path: String,
    },
    SaveAs {
        tab: TabId,
        /// Index into `containers()`.
        target: usize,
    },
    Vault {
        password: Zeroizing<String>,
        confirm: Zeroizing<String>,
        creating: bool,
        busy: bool,
        error: Option<String>,
    },
}

#[derive(Clone, PartialEq)]
enum VaultState {
    Unknown,
    NotCreated,
    Locked,
    Unlocked(KeySource),
    Failed(String),
}

/// Work a dialog button triggers once the dialog borrow has ended.
type AfterDialog = Box<dyn FnOnce(&mut DesktopApp)>;

pub struct DesktopApp {
    backend: Backend,
    ws: Option<Box<Workspace>>,
    recent: Vec<(String, String)>,
    tried_auto_open: bool,
    active_env: Option<Id>,
    tabs: Vec<RequestTab>,
    active: usize,
    next_tab: u64,
    history: Vec<HttpHistoryRow>,
    show_history: bool,
    vault: VaultState,
    dialog: Option<Dialog>,
    env_editor: Option<EnvEditor>,
    container_editor: Option<ContainerEditor>,
    secret_targets: HashMap<u64, SecretTarget>,
    next_tag: u64,
    message: Option<(String, bool)>,
    title: String,
}

const HISTORY_PAGE: usize = 200;

impl DesktopApp {
    pub fn new(backend: Backend) -> Self {
        backend.send(Command::LoadRecentWorkspaces);
        // Opens a keychain vault silently; never creates one at startup.
        backend.send(Command::UnlockVault {
            password: None,
            create: false,
        });
        backend.send(Command::LoadHistory {
            limit: HISTORY_PAGE,
            before_id: None,
        });
        let mut app = Self {
            backend,
            ws: None,
            recent: Vec::new(),
            tried_auto_open: false,
            active_env: None,
            tabs: Vec::new(),
            active: 0,
            next_tab: 1,
            history: Vec::new(),
            show_history: false,
            vault: VaultState::Unknown,
            dialog: None,
            env_editor: None,
            container_editor: None,
            secret_targets: HashMap::new(),
            next_tag: 1,
            message: None,
            title: String::new(),
        };
        app.new_tab(Request::new("Untitled"), None);
        app
    }

    fn vault_ready(&self) -> bool {
        matches!(self.vault, VaultState::Unlocked(_))
    }

    fn new_tab(&mut self, request: Request, saved: Option<Request>) {
        let id = TabId(self.next_tab);
        self.next_tab += 1;
        self.tabs.push(RequestTab::new(id, request, saved));
        self.active = self.tabs.len() - 1;
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut RequestTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn info(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), false));
    }

    fn error(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), true));
    }

    // ---- backend events -------------------------------------------------

    fn pump(&mut self) {
        while let Ok(event) = self.backend.events().try_recv() {
            self.on_event(event);
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Started {
                tab,
                job,
                unresolved,
            } => {
                if let Some(t) = self.tab_mut(tab)
                    && t.job == Some(job)
                {
                    t.response.unresolved = unresolved;
                }
            }
            Event::Http { tab, job, event } => {
                let Some(t) = self.tab_mut(tab) else { return };
                if t.job != Some(job) {
                    return;
                }
                let r = &mut t.response;
                match event {
                    HttpEvent::Sent(info) => r.sent = Some(info),
                    HttpEvent::Head(head) => r.head = Some(head),
                    HttpEvent::Progress { bytes } => r.progress = bytes,
                    HttpEvent::Done(body) => {
                        r.finish(body);
                        t.job = None;
                    }
                    HttpEvent::Failed { error, .. } => {
                        r.phase = Phase::Failed(error.to_string());
                        t.job = None;
                    }
                }
            }
            Event::RequestFailed { tab, job, error } => {
                if let Some(t) = self.tab_mut(tab)
                    && t.job == Some(job)
                {
                    t.response.phase = Phase::Failed(error.to_string());
                    t.job = None;
                }
            }
            Event::Cancelled { tab, job } => {
                if let Some(t) = self.tab_mut(tab)
                    && t.job == Some(job)
                {
                    t.response.phase = Phase::Cancelled;
                    t.job = None;
                }
            }
            Event::HistoryAdded { .. } => {
                self.backend.send(Command::LoadHistory {
                    limit: HISTORY_PAGE,
                    before_id: None,
                });
            }
            Event::History { rows } => self.history = rows,
            Event::BackgroundError { message } | Event::WorkspaceError { message } => {
                self.error(message);
            }
            Event::WorkspaceLoaded { workspace } => self.workspace_loaded(workspace),
            Event::RecentWorkspaces { items } => {
                if !self.tried_auto_open && self.ws.is_none() {
                    self.tried_auto_open = true;
                    if let Some((path, _)) = items.first()
                        && std::path::Path::new(path).exists()
                    {
                        self.backend.send(Command::OpenWorkspace(path.into()));
                    }
                }
                self.recent = items;
            }
            Event::Vault(status) => self.vault_status(status),
            Event::Imported { summary, notes } => {
                if notes.is_empty() {
                    self.info(summary);
                } else {
                    self.info(format!("{summary}. Notes: {}", notes.join("; ")));
                }
            }
            Event::SecretStored { tag, id } => self.secret_stored(tag, id),
            Event::SecretFailed { tag, message } => {
                self.secret_targets.remove(&tag);
                self.error(format!("Could not store the secret: {message}"));
            }
        }
    }

    fn workspace_loaded(&mut self, ws: Box<Workspace>) {
        for t in &mut self.tabs {
            match find_request(&ws, t.request.id) {
                Some(found) => {
                    if t.save_pending || t.saved.is_none() {
                        t.saved = Some(found.node.request.clone());
                        t.save_pending = false;
                    }
                }
                // Deleted from disk: the tab keeps its copy as a scratch.
                None => t.saved = None,
            }
        }
        let env_exists = |id: Id| ws.environments.iter().any(|e| e.environment.id == id);
        if self.active_env.is_some_and(|id| !env_exists(id)) {
            self.active_env = None;
        }
        if self.active_env.is_none() {
            self.active_env = ws.file.default_environment.filter(|id| env_exists(*id));
        }
        if !ws.problems.is_empty() {
            self.error(format!(
                "{} file(s) in the workspace could not be loaded (see the sidebar)",
                ws.problems.len()
            ));
        }
        if let Some(e) = &mut self.env_editor {
            e.sync(&ws);
        }
        self.ws = Some(ws);
    }

    fn vault_status(&mut self, status: VaultStatus) {
        match status {
            VaultStatus::Unlocked { source } => {
                self.vault = VaultState::Unlocked(source);
                if matches!(self.dialog, Some(Dialog::Vault { .. })) {
                    self.dialog = None;
                }
                self.info("Vault unlocked");
            }
            VaultStatus::NotCreated => self.vault = VaultState::NotCreated,
            VaultStatus::NeedsPassword { creating } => {
                self.vault = if creating {
                    VaultState::NotCreated
                } else {
                    VaultState::Locked
                };
                if self.dialog.is_none() || matches!(self.dialog, Some(Dialog::Vault { .. })) {
                    self.dialog = Some(Dialog::Vault {
                        password: Zeroizing::new(String::new()),
                        confirm: Zeroizing::new(String::new()),
                        creating,
                        busy: false,
                        error: None,
                    });
                }
            }
            VaultStatus::Failed { message } => {
                if let Some(Dialog::Vault { busy, error, .. }) = &mut self.dialog {
                    *busy = false;
                    *error = Some(message.clone());
                } else {
                    self.error(format!("Vault: {message}"));
                }
                if !self.vault_ready() {
                    self.vault = VaultState::Failed(message);
                }
            }
        }
    }

    fn secret_stored(&mut self, tag: u64, id: SecretId) {
        let Some(target) = self.secret_targets.remove(&tag) else {
            return;
        };
        match target {
            SecretTarget::TabAuth(tab) => {
                if let Some(t) = self.tab_mut(tab) {
                    tab::apply_auth_secret(t, id);
                }
            }
            SecretTarget::EnvVar(row) => {
                if let Some(e) = &mut self.env_editor {
                    e.apply_secret(row, id);
                }
            }
            SecretTarget::ContainerAuth => {
                if let Some(c) = &mut self.container_editor {
                    c.apply_auth_secret(id);
                }
            }
            SecretTarget::ContainerVar(row) => {
                if let Some(c) = &mut self.container_editor {
                    c.apply_var_secret(row, id);
                }
            }
        }
        self.info("Stored in the vault. Save to keep the reference.");
    }

    // ---- actions --------------------------------------------------------

    fn run(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Send(id) => self.send(id),
            Action::Cancel(id) => {
                if let Some(job) = self.tab_mut(id).and_then(|t| t.job) {
                    self.backend.send(Command::Cancel(job));
                }
            }
            Action::SaveTab(id) => {
                self.save_tab(id);
            }
            Action::Save(item) => {
                if let SaveItem::Container { meta, .. } = item.as_ref()
                    && let Some(field) = plain_secret_field(&meta.auth)
                {
                    self.error(format!(
                        "Not saved: the {field} is plain text. Store it in the vault or use a {{{{variable}}}} first."
                    ));
                    return;
                }
                self.backend.send(Command::Save(item));
            }
            Action::StoreSecret {
                target,
                existing,
                label,
                value,
            } => self.store_secret(target, existing, label, value),
            Action::CopyText(text) => {
                ctx.copy_text(text);
                self.info("Copied");
            }
            Action::Confirm { text, item } => self.dialog = Some(Dialog::Confirm { text, item }),
            Action::OpenRequest(id) => self.open_request(id),
            Action::OpenHistory(i) => {
                if let Some(row) = self.history.get(i) {
                    let mut r = Request::new("From history");
                    r.method = row.method.clone();
                    r.url = row.url.clone();
                    self.new_tab(r, None);
                }
            }
            Action::NewTab => self.new_tab(Request::new("Untitled"), None),
            Action::CloseTab(id) => {
                if self.tabs.iter().any(|t| t.id == id && t.is_dirty()) {
                    self.dialog = Some(Dialog::DiscardTab(id));
                } else {
                    self.close_tab(id);
                }
            }
            Action::EditContainer(target) => {
                self.container_editor = Some(ContainerEditor::new(target));
            }
            Action::NewItem(kind) => {
                self.dialog = Some(Dialog::NewName {
                    kind,
                    name: String::new(),
                });
            }
            Action::OpenCurlDialog => {
                self.dialog = Some(Dialog::Curl {
                    text: String::new(),
                    error: None,
                });
            }
            Action::ImportCurl { tab, text } => {
                if let Err(e) = self.import_curl(tab, &text) {
                    match tab {
                        // Typed into a URL field: put the text back.
                        Some(id) => {
                            if let Some(t) = self.tab_mut(id) {
                                t.request.url = text;
                            }
                            self.error(format!("Not imported: {e}"));
                        }
                        None => {
                            self.dialog = Some(Dialog::Curl {
                                text,
                                error: Some(e.to_string()),
                            });
                        }
                    }
                }
            }
            Action::OpenEnvironments => {
                if let Some(ws) = &self.ws {
                    let editor = match self
                        .active_env
                        .and_then(|id| ws.environments.iter().find(|e| e.environment.id == id))
                    {
                        Some(f) => EnvEditor::environment(&f.environment, f.path.clone()),
                        None => EnvEditor::globals(&ws.globals),
                    };
                    self.env_editor = Some(editor);
                }
            }
        }
    }

    /// Import from the paste dialog; on failure the dialog comes back with
    /// the text and the error.
    fn run_import(&mut self, text: String) {
        if let Err(e) = self.import_curl(None, &text) {
            self.dialog = Some(Dialog::Curl {
                text,
                error: Some(e.to_string()),
            });
        }
    }

    fn close_tab(&mut self, id: TabId) {
        if let Some(pos) = self.tabs.iter().position(|t| t.id == id) {
            // Cancels a running request and deletes the spilled body.
            self.backend.send(Command::CloseTab(id));
            self.tabs.remove(pos);
            if self.active >= self.tabs.len() {
                self.active = self.tabs.len().saturating_sub(1);
            }
        }
    }

    fn open_request(&mut self, id: Id) {
        if let Some(pos) = self.tabs.iter().position(|t| t.request.id == id) {
            self.active = pos;
            return;
        }
        let Some(found) = self.ws.as_ref().and_then(|ws| find_request(ws, id)) else {
            return;
        };
        let r = found.node.request.clone();
        self.new_tab(r.clone(), Some(r));
    }

    fn send(&mut self, id: TabId) {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        if self.tabs[pos].job.is_some() {
            return;
        }
        let send = self.build_send(&self.tabs[pos]);
        let job = self.backend.send_request(send);
        let t = &mut self.tabs[pos];
        t.job = Some(job);
        t.response = ResponseState {
            phase: Phase::Running,
            ..ResponseState::default()
        };
    }

    fn build_send(&self, t: &RequestTab) -> SendRequest {
        let mut send = SendRequest::scratch(t.id, t.request.clone());
        let Some(ws) = &self.ws else { return send };
        send.workspace = Some(WorkspaceRef {
            id: ws.file.id,
            root: ws.root.clone(),
        });
        send.globals = ws.globals.variables.clone();
        send.environment = self.active_env.and_then(|id| {
            ws.environments
                .iter()
                .find(|e| e.environment.id == id)
                .map(|e| e.environment.clone())
        });
        if let Some(found) = find_request(ws, t.request.id) {
            send.collection = Some(found.collection.clone());
            send.folders = found.folders.into_iter().cloned().collect();
        }
        send
    }

    /// Returns true if a save was sent (a scratch tab opens "Save to"
    /// instead and returns false).
    fn save_tab(&mut self, id: TabId) -> bool {
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return false;
        };
        if let Some(field) = plain_secret_field(&self.tabs[pos].request.auth) {
            self.tabs[pos].section = tab::Section::Auth;
            self.error(format!(
                "Not saved: the {field} is plain text. Store it in the vault or use a {{{{variable}}}} first."
            ));
            return false;
        }
        let Some(found) = self
            .ws
            .as_ref()
            .and_then(|ws| find_request(ws, self.tabs[pos].request.id))
        else {
            if self
                .ws
                .as_ref()
                .is_some_and(|ws| !ws.collections.is_empty())
            {
                self.dialog = Some(Dialog::SaveAs { tab: id, target: 0 });
            } else {
                self.error("Open a workspace and add a collection to save requests");
            }
            return false;
        };
        let item = SaveItem::Request {
            parent_dir: found.parent.dir.clone(),
            request: self.tabs[pos].request.clone(),
            current_path: Some(found.node.path.clone()),
        };
        self.tabs[pos].save_pending = true;
        self.backend.send(Command::Save(Box::new(item)));
        true
    }

    /// Parses `text` into the given tab, or a new one. Imported credentials
    /// go straight to the vault when it is unlocked.
    fn import_curl(&mut self, tab: Option<TabId>, text: &str) -> Result<(), bf_core::CurlError> {
        let import = bf_core::parse_curl(text)?;
        let id = match tab.and_then(|id| self.tabs.iter().position(|t| t.id == id)) {
            Some(pos) => {
                let t = &mut self.tabs[pos];
                // Keep the tab's identity (and its saved name, if any).
                let keep_id = t.request.id;
                let keep_name = t.saved.as_ref().map(|s| s.name.clone());
                t.request = import.request;
                t.request.id = keep_id;
                if let Some(name) = keep_name {
                    t.request.name = name;
                }
                t.id
            }
            None => {
                self.new_tab(import.request, None);
                self.tabs[self.active].id
            }
        };
        let mut note = "Imported from cURL".to_owned();
        if !import.ignored.is_empty() {
            note = format!("{note}; ignored: {}", import.ignored.join(", "));
        }
        let Some(pos) = self.tabs.iter().position(|t| t.id == id) else {
            return Ok(());
        };
        if plain_secret_field(&self.tabs[pos].request.auth).is_some() {
            if self.vault_ready() {
                let value = take_plain_secret(&mut self.tabs[pos].request.auth);
                let label = format!("{} auth", self.tabs[pos].request.name);
                self.store_secret(SecretTarget::TabAuth(id), None, label, value);
                note.push_str("; credentials moved to the vault");
            } else {
                note.push_str("; credentials stay in this tab until stored in the vault");
            }
            self.tabs[pos].section = tab::Section::Auth;
        }
        self.info(note);
        Ok(())
    }

    fn store_secret(
        &mut self,
        target: SecretTarget,
        existing: Option<SecretId>,
        label: String,
        value: Zeroizing<String>,
    ) {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.secret_targets.insert(tag, target);
        self.backend.send(Command::PutSecret {
            tag,
            existing,
            kind: SecretKind::Token,
            label,
            value,
        });
    }

    /// Every collection and folder, depth-first, with its path for display.
    fn containers(&self) -> Vec<(String, ContainerRef)> {
        fn walk(node: &ContainerNode, prefix: &str, out: &mut Vec<(String, ContainerRef)>) {
            let label = if prefix.is_empty() {
                node.meta.name.clone()
            } else {
                format!("{prefix} / {}", node.meta.name)
            };
            out.push((label.clone(), container_ref(node)));
            for child in &node.children {
                if let Node::Folder(f) = child {
                    walk(f, &label, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(ws) = &self.ws {
            for c in &ws.collections {
                walk(c, "", &mut out);
            }
        }
        out
    }

    fn save_as(&mut self, id: TabId, target: usize) {
        let Some(parent) = self.containers().into_iter().nth(target).map(|(_, c)| c) else {
            return;
        };
        let Some(t) = self.tab_mut(id) else { return };
        if t.request.name.trim().is_empty() {
            t.request.name = "Untitled".into();
        }
        let request = t.request.clone();
        t.saved = Some(request.clone());
        t.save_pending = true;
        self.backend
            .send(Command::Save(Box::new(SaveItem::NewRequest {
                parent,
                request,
            })));
    }

    fn create_named(&mut self, kind: NewKind, name: String) {
        let item = match kind {
            NewKind::Collection => SaveItem::NewCollection { name },
            NewKind::Folder(parent) => SaveItem::NewFolder { parent, name },
            NewKind::Request(parent) => {
                let request = Request::new(name);
                // The tab shows the request at once; the reload confirms it.
                self.new_tab(request.clone(), Some(request.clone()));
                if let Some(t) = self.tabs.last_mut() {
                    t.save_pending = true;
                }
                SaveItem::NewRequest { parent, request }
            }
        };
        self.backend.send(Command::Save(Box::new(item)));
    }

    // ---- views ----------------------------------------------------------

    fn top_bar(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let ws_label = self
                .ws
                .as_ref()
                .map_or("No workspace".to_owned(), |w| w.file.name.clone());
            ui.menu_button(RichText::new(ws_label).strong(), |ui| {
                if self.ws.is_some() && ui.button("Import from Postman…").clicked() {
                    self.dialog = Some(Dialog::ImportPostman {
                        path: String::new(),
                    });
                    ui.close();
                }
                if ui.button("Open or create workspace…").clicked() {
                    self.dialog = Some(Dialog::Workspace {
                        path: String::new(),
                        name: String::new(),
                    });
                    ui.close();
                }
                if !self.recent.is_empty() {
                    ui.separator();
                    ui.weak("Recent");
                    for (path, name) in &self.recent {
                        if ui.button(format!("{name}  ({path})")).clicked() {
                            self.backend.send(Command::OpenWorkspace(path.into()));
                            ui.close();
                        }
                    }
                }
            });
            ui.separator();

            if let Some(ws) = &self.ws {
                let current = self
                    .active_env
                    .and_then(|id| ws.environments.iter().find(|e| e.environment.id == id));
                let label =
                    current.map_or("No environment".to_owned(), |e| e.environment.name.clone());
                let mut selected = self.active_env;
                egui::ComboBox::from_id_salt("env")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selected, None, "No environment");
                        for e in &ws.environments {
                            ui.selectable_value(
                                &mut selected,
                                Some(e.environment.id),
                                &e.environment.name,
                            );
                        }
                    });
                self.active_env = selected;
                if current.is_some_and(|e| e.environment.production) {
                    ui.label(
                        RichText::new(" PRODUCTION ")
                            .strong()
                            .color(egui::Color32::WHITE)
                            .background_color(egui::Color32::from_rgb(190, 40, 40)),
                    );
                }
                if ui.button("Environments…").clicked() {
                    actions.push(Action::OpenEnvironments);
                }
                ui.separator();
            }

            let (label, hint) = match &self.vault {
                VaultState::Unknown => ("Vault…", "Checking the vault"),
                VaultState::NotCreated => {
                    ("Set up vault", "Create the encrypted store for secrets")
                }
                VaultState::Locked => ("Unlock vault", "Enter the master password"),
                VaultState::Unlocked(KeySource::Keychain) => {
                    ("Vault unlocked", "Key in the OS keychain")
                }
                VaultState::Unlocked(KeySource::Password) => {
                    ("Vault unlocked", "Unlocked with the master password")
                }
                VaultState::Failed(_) => ("Vault error", "Click to retry"),
            };
            if ui.button(label).on_hover_text(hint).clicked() {
                match &self.vault {
                    VaultState::NotCreated => self.backend.send(Command::UnlockVault {
                        password: None,
                        create: true,
                    }),
                    VaultState::Locked | VaultState::Failed(_) | VaultState::Unknown => {
                        self.backend.send(Command::UnlockVault {
                            password: None,
                            create: false,
                        });
                    }
                    VaultState::Unlocked(_) => {}
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.toggle_value(&mut self.show_history, "History");
            });
        });
    }

    fn sidebar(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let Some(ws) = &self.ws else {
            ui.add_space(8.0);
            ui.label("No workspace is open.");
            ui.weak("A workspace is a folder of JSON files you can keep in git.");
            ui.add_space(6.0);
            if !self.recent.is_empty() {
                ui.strong("Recent");
                for (path, name) in &self.recent {
                    if ui.link(name).on_hover_text(path).clicked() {
                        self.backend.send(Command::OpenWorkspace(path.into()));
                    }
                }
            }
            return;
        };
        ui.horizontal(|ui| {
            ui.strong("Collections");
            if ui
                .small_button("+")
                .on_hover_text("New collection")
                .clicked()
            {
                actions.push(Action::NewItem(NewKind::Collection));
            }
        });
        if !ws.problems.is_empty() {
            egui::CollapsingHeader::new(
                RichText::new(format!("{} file(s) not loaded", ws.problems.len()))
                    .color(egui::Color32::from_rgb(230, 150, 50)),
            )
            .show(ui, |ui| {
                for p in &ws.problems {
                    ui.label(format!("{}: {}", p.path.display(), p.message));
                }
            });
        }
        let active = self.tabs.get(self.active).map(|t| t.request.id);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if ws.collections.is_empty() {
                    ui.weak("No collections yet. Use + to add one.");
                }
                for c in &ws.collections {
                    tree(ui, c, active, actions);
                }
            });
    }

    fn history_panel(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            ui.strong("History");
            if ui.small_button("Refresh").clicked() {
                self.backend.send(Command::LoadHistory {
                    limit: HISTORY_PAGE,
                    before_id: None,
                });
            }
        });
        ui.weak("Secrets are masked. Click to open as a new tab.");
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                for (i, row) in self.history.iter().enumerate() {
                    let status = row.status.map_or("ERR".to_owned(), |s| s.to_string());
                    let color = row.status.map_or(
                        egui::Color32::from_rgb(220, 70, 60),
                        crate::widgets::status_color,
                    );
                    let resp = ui
                        .horizontal(|ui| {
                            ui.label(RichText::new(status).monospace().color(color));
                            ui.label(RichText::new(&row.method).monospace().strong());
                            ui.add(
                                egui::Label::new(&row.url)
                                    .truncate()
                                    .sense(egui::Sense::click()),
                            )
                        })
                        .inner;
                    let mut hover = row.duration_ms.map_or(String::new(), |d| format!("{d} ms"));
                    if let Some(e) = &row.error {
                        hover = format!("{hover} {e}");
                    }
                    if resp
                        .on_hover_text(format!("{}\n{hover}", row.url))
                        .clicked()
                    {
                        actions.push(Action::OpenHistory(i));
                    }
                }
            });
    }

    fn tab_strip(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        egui::ScrollArea::horizontal()
            .id_salt("tabs")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (i, t) in self.tabs.iter().enumerate() {
                        let running = if t.job.is_some() { " ⟳" } else { "" };
                        if ui
                            .selectable_label(i == self.active, format!("{}{running}", t.title()))
                            .clicked()
                        {
                            self.active = i;
                        }
                        if ui.small_button("×").on_hover_text("Close tab").clicked() {
                            actions.push(Action::CloseTab(t.id));
                        }
                        ui.separator();
                    }
                    if ui
                        .small_button("+")
                        .on_hover_text("New tab (Ctrl+T)")
                        .clicked()
                    {
                        actions.push(Action::NewTab);
                    }
                    if ui
                        .small_button("Paste cURL")
                        .on_hover_text("Import a curl command into a new tab")
                        .clicked()
                    {
                        actions.push(Action::OpenCurlDialog);
                    }
                });
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let containers = if matches!(self.dialog, Some(Dialog::SaveAs { .. })) {
            self.containers()
        } else {
            Vec::new()
        };
        let Some(dialog) = &mut self.dialog else {
            return;
        };
        let mut close = false;
        let mut after: Option<AfterDialog> = None;
        let modal = egui::Modal::new(egui::Id::unique("dialog")).show(ctx, |ui| {
            ui.set_width(440.0);
            match dialog {
                Dialog::Workspace { path, name } => {
                    ui.heading("Open or create a workspace");
                    ui.label("Folder");
                    ui.add(
                        TextEdit::singleline(path)
                            .desired_width(f32::INFINITY)
                            .hint_text(r"D:\work\my-api-workspace"),
                    );
                    ui.label("Name (only when creating)");
                    ui.add(TextEdit::singleline(name).desired_width(f32::INFINITY));
                    ui.horizontal(|ui| {
                        let has_path = !path.trim().is_empty();
                        if ui.add_enabled(has_path, egui::Button::new("Open")).clicked() {
                            let p = path.trim().into();
                            after = Some(Box::new(move |s| {
                                s.backend.send(Command::OpenWorkspace(p));
                            }));
                            close = true;
                        }
                        if ui
                            .add_enabled(
                                has_path && !name.trim().is_empty(),
                                egui::Button::new("Create"),
                            )
                            .clicked()
                        {
                            let (root, name) = (path.trim().into(), name.trim().to_owned());
                            after = Some(Box::new(move |s| {
                                s.backend.send(Command::CreateWorkspace { root, name });
                            }));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::NewName { kind, name } => {
                    let what = match kind {
                        NewKind::Collection => "collection",
                        NewKind::Folder(_) => "folder",
                        NewKind::Request(_) => "request",
                    };
                    ui.heading(format!("New {what}"));
                    let r = ui.add(TextEdit::singleline(name).desired_width(f32::INFINITY));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    // Focus once when the dialog opens; refocusing every
                    // frame would swallow the Enter key.
                    if name.is_empty() && !enter {
                        r.request_focus();
                    }
                    ui.horizontal(|ui| {
                        let ok = !name.trim().is_empty();
                        if ui.add_enabled(ok, egui::Button::new("Create")).clicked()
                            || (ok && enter)
                        {
                            let (k, n) = (kind.clone(), name.trim().to_owned());
                            after = Some(Box::new(move |s| s.create_named(k, n)));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Confirm { text, item } => {
                    ui.heading("Are you sure?");
                    ui.label(text.as_str());
                    ui.weak("Files are deleted from the workspace folder (git can restore them).");
                    ui.horizontal(|ui| {
                        if ui
                            .button(RichText::new("Delete").color(egui::Color32::from_rgb(220, 70, 60)))
                            .clicked()
                        {
                            let item = item.clone();
                            after = Some(Box::new(move |s| {
                                s.backend.send(Command::Save(item));
                            }));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Curl { text, error } => {
                    ui.heading("Paste a cURL command");
                    ui.weak("It is parsed, never run. bash and Windows cmd copies both work.");
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        ui.add(
                            TextEdit::multiline(text)
                                .code_editor()
                                .desired_rows(8)
                                .desired_width(f32::INFINITY)
                                .hint_text("curl 'https://api.example.com/items'"),
                        );
                    });
                    if let Some(e) = error {
                        ui.colored_label(egui::Color32::from_rgb(220, 70, 60), e.as_str());
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!text.trim().is_empty(), egui::Button::new("Import"))
                            .clicked()
                        {
                            let text = std::mem::take(text);
                            after = Some(Box::new(move |s| {
                                s.run_import(text);
                            }));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::ImportPostman { path } => {
                    ui.heading("Import from Postman");
                    ui.label("Collection (v2.0 or v2.1), environment, or globals export file");
                    ui.add(
                        TextEdit::singleline(path)
                            .desired_width(f32::INFINITY)
                            .hint_text(r"C:\Users\me\Downloads\shop.postman_collection.json"),
                    );
                    ui.weak(
                        "Credentials in the file are moved into the vault, so unlock it first. \
                         Scripts are kept but not run.",
                    );
                    ui.horizontal(|ui| {
                        let p = path.trim().trim_matches('"').to_owned();
                        if ui
                            .add_enabled(!p.is_empty(), egui::Button::new("Import"))
                            .clicked()
                        {
                            after = Some(Box::new(move |s| {
                                s.backend.send(Command::ImportPostman(p.into()));
                                s.info("Importing…");
                            }));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::SaveAs { tab, target } => {
                    let id = *tab;
                    ui.heading("Save request to");
                    egui::ComboBox::from_id_salt("save-as")
                        .width(400.0)
                        .selected_text(containers.get(*target).map_or("", |(l, _)| l.as_str()))
                        .show_ui(ui, |ui| {
                            for (i, (label, _)) in containers.iter().enumerate() {
                                ui.selectable_value(target, i, label);
                            }
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            let t = *target;
                            after = Some(Box::new(move |s| s.save_as(id, t)));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::DiscardTab(id) => {
                    let id = *id;
                    ui.heading("Discard changes?");
                    ui.label("This tab has unsaved changes.");
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            after = Some(Box::new(move |s| {
                                if s.save_tab(id) {
                                    s.close_tab(id);
                                }
                            }));
                            close = true;
                        }
                        if ui.button("Discard").clicked() {
                            after = Some(Box::new(move |s| s.close_tab(id)));
                            close = true;
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
                Dialog::Vault {
                    password,
                    confirm,
                    creating,
                    busy,
                    error,
                } => {
                    ui.heading(if *creating {
                        "Create the vault"
                    } else {
                        "Unlock the vault"
                    });
                    ui.label(if *creating {
                        "No OS keychain is available. Choose a master password; it cannot be recovered."
                    } else {
                        "This vault is protected by a master password."
                    });
                    let r = ui.add(
                        TextEdit::singleline(&mut **password)
                            .password(true)
                            .hint_text("master password"),
                    );
                    if *creating {
                        ui.add(
                            TextEdit::singleline(&mut **confirm)
                                .password(true)
                                .hint_text("repeat password"),
                        );
                    }
                    if let Some(e) = error {
                        ui.colored_label(egui::Color32::from_rgb(220, 70, 60), e.as_str());
                    }
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.horizontal(|ui| {
                        let matches = !*creating || **password == **confirm;
                        let ok = !password.is_empty() && matches && !*busy;
                        let label = if *creating { "Create" } else { "Unlock" };
                        if ui.add_enabled(ok, egui::Button::new(label)).clicked() || (ok && enter) {
                            *busy = true;
                            *error = None;
                            let pw = std::mem::take(password);
                            confirm.clear();
                            let create = *creating;
                            after = Some(Box::new(move |s| {
                                s.backend.send(Command::UnlockVault {
                                    password: Some(pw),
                                    create,
                                });
                            }));
                        }
                        if *busy {
                            ui.spinner();
                        }
                        if !matches {
                            ui.weak("Passwords differ");
                        }
                        if ui.button("Cancel").clicked() {
                            close = true;
                        }
                    });
                }
            }
        });
        if modal.should_close() && !matches!(self.dialog, Some(Dialog::Vault { busy: true, .. })) {
            close = true;
        }
        if close {
            self.dialog = None;
        }
        if let Some(f) = after {
            f(self);
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (send, save, new, close) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::S),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::T),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::W),
            )
        });
        let current = self.tabs.get(self.active).map(|t| t.id);
        if new {
            actions.push(Action::NewTab);
        }
        if let Some(id) = current {
            if send {
                actions.push(Action::Send(id));
            }
            if save {
                actions.push(Action::SaveTab(id));
            }
            if close {
                actions.push(Action::CloseTab(id));
            }
        }
    }
}

impl eframe::App for DesktopApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.pump();

        let title = match &self.ws {
            Some(ws) => format!("{} - Backforge", ws.file.name),
            None => "Backforge".to_owned(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        let mut actions = Vec::new();
        if self.dialog.is_none() {
            self.shortcuts(&ctx, &mut actions);
        }

        egui::Panel::top("top").show(ui, |ui| self.top_bar(ui, &mut actions));
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| match &self.message {
                Some((text, is_error)) => {
                    let color = if *is_error {
                        egui::Color32::from_rgb(220, 70, 60)
                    } else {
                        ui.visuals().weak_text_color()
                    };
                    ui.colored_label(color, text.as_str());
                    if ui.small_button("×").clicked() {
                        self.message = None;
                    }
                }
                None => {
                    ui.weak("Ready");
                }
            });
        });
        egui::Panel::left("sidebar")
            .resizable(true)
            .default_size(260.0)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.sidebar(ui, &mut actions);
            });
        if self.show_history {
            egui::Panel::right("history")
                .resizable(true)
                .default_size(320.0)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    self.history_panel(ui, &mut actions);
                });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            self.tab_strip(ui, &mut actions);
            ui.separator();
            let vault_ready = self.vault_ready();
            let Some(tab) = self.tabs.get_mut(self.active) else {
                ui.weak("No open tabs. Press Ctrl+T or + for a new request.");
                return;
            };
            egui::Panel::bottom("response")
                .resizable(true)
                .default_size(340.0)
                .show(ui, |ui| {
                    // Panels keep the size their content used last frame;
                    // fill it so an empty response does not shrink the panel.
                    ui.set_min_height(ui.available_height());
                    tab::response_view(ui, tab, &mut actions);
                });
            egui::CentralPanel::default().show(ui, |ui| {
                tab::request_editor(ui, tab, vault_ready, &mut actions)
            });
        });

        let vault_ready = self.vault_ready();
        if let (Some(editor), Some(ws)) = (&mut self.env_editor, &self.ws) {
            editor.show(&ctx, ws, vault_ready, &mut actions);
            if !editor.open {
                self.env_editor = None;
            }
        }
        if let Some(editor) = &mut self.container_editor {
            editor.show(&ctx, vault_ready, &mut actions);
            if !editor.open {
                self.container_editor = None;
            }
        }
        self.dialogs(&ctx);

        for a in actions {
            self.run(a, &ctx);
        }
    }
}

/// A request found in the tree, with what resolving it needs.
pub struct Found<'a> {
    pub node: &'a RequestNode,
    pub parent: &'a ContainerNode,
    /// Nearest first.
    pub folders: Vec<&'a Container>,
    pub collection: &'a Container,
}

pub fn find_request(ws: &Workspace, id: Id) -> Option<Found<'_>> {
    fn walk<'a>(
        node: &'a ContainerNode,
        id: Id,
        chain: &mut Vec<&'a ContainerNode>,
    ) -> Option<&'a RequestNode> {
        chain.push(node);
        for child in &node.children {
            match child {
                Node::Request(r) if r.request.id == id => return Some(r),
                Node::Folder(f) => {
                    if let Some(r) = walk(f, id, chain) {
                        return Some(r);
                    }
                }
                Node::Request(_) => {}
            }
        }
        chain.pop();
        None
    }
    for c in &ws.collections {
        let mut chain = Vec::new();
        if let Some(node) = walk(c, id, &mut chain) {
            let parent = *chain.last()?;
            let folders = chain[1..].iter().rev().map(|n| &n.meta).collect();
            return Some(Found {
                node,
                parent,
                folders,
                collection: &chain[0].meta,
            });
        }
    }
    None
}

fn container_ref(node: &ContainerNode) -> ContainerRef {
    ContainerRef {
        dir: node.dir.clone(),
        is_collection: node.is_collection,
        meta: node.meta.clone(),
    }
}

fn tree(ui: &mut egui::Ui, node: &ContainerNode, active: Option<Id>, actions: &mut Vec<Action>) {
    let resp = egui::CollapsingHeader::new(&node.meta.name)
        .id_salt(node.meta.id)
        .default_open(node.is_collection)
        .show(ui, |ui| {
            if node.children.is_empty() {
                ui.weak("empty");
            }
            for child in &node.children {
                match child {
                    Node::Folder(f) => tree(ui, f, active, actions),
                    Node::Request(r) => {
                        let label = format!("{:<6} {}", r.request.method, r.request.name);
                        let row = ui.selectable_label(
                            active == Some(r.request.id),
                            RichText::new(label).monospace(),
                        );
                        if row.clicked() {
                            actions.push(Action::OpenRequest(r.request.id));
                        }
                        row.context_menu(|ui| {
                            if ui.button("Delete…").clicked() {
                                actions.push(Action::Confirm {
                                    text: format!("Delete request \"{}\"?", r.request.name),
                                    item: Box::new(SaveItem::DeleteFile(r.path.clone())),
                                });
                                ui.close();
                            }
                        });
                    }
                }
            }
        });
    resp.header_response.context_menu(|ui| {
        if ui.button("New request…").clicked() {
            actions.push(Action::NewItem(NewKind::Request(container_ref(node))));
            ui.close();
        }
        if ui.button("New folder…").clicked() {
            actions.push(Action::NewItem(NewKind::Folder(container_ref(node))));
            ui.close();
        }
        if ui.button("Settings (auth, variables)…").clicked() {
            actions.push(Action::EditContainer(container_ref(node)));
            ui.close();
        }
    });
}

/// The auth field that would be written to disk as plain text, if any.
/// Values that are only `{{variables}}` are fine: they hold no secret.
pub fn plain_secret_field(auth: &bf_core::Auth) -> Option<&'static str> {
    use bf_core::{Auth, SecretValue};
    let (field, value) = match auth {
        Auth::Basic { password, .. } => ("basic auth password", password),
        Auth::Bearer { token } => ("bearer token", token),
        Auth::ApiKey { value, .. } => ("API key value", value),
        Auth::Inherit | Auth::None => return None,
    };
    match value {
        SecretValue::Plain(v) if !v.is_empty() && !is_only_variables(v) => Some(field),
        _ => None,
    }
}

fn is_only_variables(v: &str) -> bool {
    let mut rest = v.trim();
    while let Some(start) = rest.strip_prefix("{{") {
        match start.find("}}") {
            Some(end) => rest = start[end + 2..].trim_start(),
            None => return false,
        }
    }
    rest.is_empty()
}

/// Moves the plain secret out of `auth` (leaving it empty) for storing.
fn take_plain_secret(auth: &mut bf_core::Auth) -> Zeroizing<String> {
    use bf_core::{Auth, SecretValue};
    let field = match auth {
        Auth::Basic { password, .. } => password,
        Auth::Bearer { token } => token,
        Auth::ApiKey { value, .. } => value,
        Auth::Inherit | Auth::None => return Zeroizing::new(String::new()),
    };
    match field {
        SecretValue::Plain(v) => Zeroizing::new(std::mem::take(v)),
        SecretValue::Ref { .. } => Zeroizing::new(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bf_core::{Auth, SecretValue};

    #[test]
    fn plain_secrets_block_saving_but_variables_do_not() {
        let bearer = |v: &str| Auth::Bearer {
            token: SecretValue::Plain(v.into()),
        };
        assert_eq!(plain_secret_field(&bearer("abc")), Some("bearer token"));
        assert_eq!(plain_secret_field(&bearer("{{token}}")), None);
        assert_eq!(plain_secret_field(&bearer(" {{a}}{{b}} ")), None);
        assert_eq!(plain_secret_field(&bearer("x{{a}}")), Some("bearer token"));
        assert_eq!(plain_secret_field(&bearer("")), None);
        assert_eq!(
            plain_secret_field(&Auth::Bearer {
                token: SecretValue::Ref {
                    secret: "id".into()
                }
            }),
            None
        );
    }
}
