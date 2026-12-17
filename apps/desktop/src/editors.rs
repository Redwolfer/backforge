//! Windows that edit workspace items other than requests: environments and
//! globals, and collection or folder settings.

use std::collections::HashMap;
use std::path::PathBuf;

use bf_app::{ContainerRef, SaveItem, Workspace};
use bf_core::{Container, Environment, Globals, Id, SecretId, VarValue, Variable};
use eframe::egui::{self, TextEdit};
use zeroize::Zeroizing;

use crate::app::{Action, SecretTarget};
use crate::widgets;

#[derive(Clone, PartialEq)]
pub enum EnvTarget {
    Globals,
    Environment { id: Id, path: PathBuf },
}

/// Edits one environment (or the globals) as a draft until Save.
pub struct EnvEditor {
    pub open: bool,
    target: EnvTarget,
    name: String,
    production: bool,
    vars: Vec<Variable>,
    bufs: HashMap<usize, Zeroizing<String>>,
    /// The environment as loaded, for fields this window does not edit.
    base: Option<Environment>,
}

impl EnvEditor {
    pub fn globals(globals: &Globals) -> Self {
        Self {
            open: true,
            target: EnvTarget::Globals,
            name: "Globals".into(),
            production: false,
            vars: globals.variables.clone(),
            bufs: HashMap::new(),
            base: None,
        }
    }

    pub fn environment(env: &Environment, path: PathBuf) -> Self {
        Self {
            open: true,
            target: EnvTarget::Environment { id: env.id, path },
            name: env.name.clone(),
            production: env.production,
            vars: env.variables.clone(),
            bufs: HashMap::new(),
            base: Some(env.clone()),
        }
    }

    /// After a reload: follow a renamed file, or close if it was deleted.
    pub fn sync(&mut self, ws: &Workspace) {
        if let EnvTarget::Environment { id, path } = &mut self.target {
            match ws.environments.iter().find(|e| e.environment.id == *id) {
                Some(f) => *path = f.path.clone(),
                None => self.open = false,
            }
        }
    }

    pub fn apply_secret(&mut self, row: usize, id: SecretId) {
        if let Some(v) = self.vars.get_mut(row) {
            v.value = VarValue::Secret { secret: id };
        }
    }

    pub fn show(
        &mut self,
        ctx: &egui::Context,
        ws: &Workspace,
        vault_ready: bool,
        actions: &mut Vec<Action>,
    ) {
        let mut open = self.open;
        let mut switch_to: Option<EnvEditor> = None;
        egui::Window::new("Environments")
            .open(&mut open)
            .default_size([760.0, 420.0])
            .show(ctx, |ui| {
                egui::Panel::left("env-list")
                    .resizable(false)
                    .exact_size(170.0)
                    .show(ui, |ui| {
                        let is = |t: &EnvTarget| *t == self.target;
                        if ui
                            .selectable_label(is(&EnvTarget::Globals), "Globals")
                            .clicked()
                        {
                            switch_to = Some(EnvEditor::globals(&ws.globals));
                        }
                        ui.separator();
                        for f in &ws.environments {
                            let t = EnvTarget::Environment {
                                id: f.environment.id,
                                path: f.path.clone(),
                            };
                            if ui.selectable_label(is(&t), &f.environment.name).clicked() {
                                switch_to =
                                    Some(EnvEditor::environment(&f.environment, f.path.clone()));
                            }
                        }
                        ui.separator();
                        if ui.button("+ New environment").clicked() {
                            actions.push(Action::Save(Box::new(SaveItem::Environment {
                                environment: Environment::new("New environment"),
                                current_path: None,
                            })));
                        }
                    });
                egui::CentralPanel::default().show(ui, |ui| self.form(ui, vault_ready, actions));
            });
        if let Some(next) = switch_to {
            *self = next;
        }
        self.open = open && self.open;
    }

    fn form(&mut self, ui: &mut egui::Ui, vault_ready: bool, actions: &mut Vec<Action>) {
        if let EnvTarget::Environment { .. } = self.target {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.add(
                    TextEdit::singleline(&mut self.name)
                        .desired_width(220.0)
                        .min_size(egui::vec2(220.0, 0.0)),
                );
                ui.checkbox(&mut self.production, "Production")
                    .on_hover_text("Requests with this environment show a warning");
            });
        } else {
            ui.weak("Global variables apply to every request; any other scope overrides them.");
        }
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .max_height(ui.available_height() - 36.0)
            .show(ui, |ui| {
                for (row, store) in widgets::variables_table(
                    ui,
                    "env-vars",
                    &mut self.vars,
                    &mut self.bufs,
                    vault_ready,
                ) {
                    let key = self.vars.get(row).map_or("", |v| v.key.as_str());
                    actions.push(Action::StoreSecret {
                        target: SecretTarget::EnvVar(row),
                        existing: store.existing,
                        label: format!("{} / {key}", self.name),
                        value: store.value,
                    });
                }
            });
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                let item = match &self.target {
                    EnvTarget::Globals => SaveItem::Globals(Globals {
                        variables: self.vars.clone(),
                        ..Globals::default()
                    }),
                    EnvTarget::Environment { path, .. } => {
                        let mut env = self.base.clone().unwrap_or_else(|| Environment::new(""));
                        env.name = self.name.clone();
                        env.production = self.production;
                        env.variables = self.vars.clone();
                        SaveItem::Environment {
                            environment: env,
                            current_path: Some(path.clone()),
                        }
                    }
                };
                actions.push(Action::Save(Box::new(item)));
            }
            if let EnvTarget::Environment { path, .. } = &self.target
                && ui.button("Delete…").clicked()
            {
                actions.push(Action::Confirm {
                    text: format!("Delete environment \"{}\"?", self.name),
                    item: Box::new(SaveItem::DeleteFile(path.clone())),
                });
                self.open = false;
            }
        });
    }
}

/// Edits a collection's or folder's name, auth, and variables.
pub struct ContainerEditor {
    pub open: bool,
    target: ContainerRef,
    draft: Container,
    auth_buf: Option<Zeroizing<String>>,
    bufs: HashMap<usize, Zeroizing<String>>,
}

impl ContainerEditor {
    pub fn new(target: ContainerRef) -> Self {
        Self {
            open: true,
            draft: target.meta.clone(),
            target,
            auth_buf: None,
            bufs: HashMap::new(),
        }
    }

    pub fn apply_auth_secret(&mut self, id: SecretId) {
        widgets::set_auth_secret(&mut self.draft.auth, id);
        self.auth_buf = None;
    }

    pub fn apply_var_secret(&mut self, row: usize, id: SecretId) {
        if let Some(v) = self.draft.variables.get_mut(row) {
            v.value = VarValue::Secret { secret: id };
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, vault_ready: bool, actions: &mut Vec<Action>) {
        let kind = if self.target.is_collection {
            "Collection"
        } else {
            "Folder"
        };
        let mut open = self.open;
        egui::Window::new(format!("{kind} settings"))
            .open(&mut open)
            .default_size([640.0, 420.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(
                        TextEdit::singleline(&mut self.draft.name)
                            .desired_width(260.0)
                            .min_size(egui::vec2(260.0, 0.0)),
                    );
                });
                ui.add_space(6.0);
                ui.strong("Auth");
                ui.weak("Requests inside that use \"Inherit from parent\" get this auth.");
                if let Some(store) = widgets::auth_editor(
                    ui,
                    "container-auth",
                    &mut self.draft.auth,
                    !self.target.is_collection,
                    &mut self.auth_buf,
                    vault_ready,
                ) {
                    actions.push(Action::StoreSecret {
                        target: SecretTarget::ContainerAuth,
                        existing: store.existing,
                        label: format!("{} auth", self.draft.name),
                        value: store.value,
                    });
                }
                ui.add_space(6.0);
                ui.strong("Variables");
                for (row, store) in widgets::variables_table(
                    ui,
                    "container-vars",
                    &mut self.draft.variables,
                    &mut self.bufs,
                    vault_ready,
                ) {
                    actions.push(Action::StoreSecret {
                        target: SecretTarget::ContainerVar(row),
                        existing: store.existing,
                        label: format!("{} / variable", self.draft.name),
                        value: store.value,
                    });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        actions.push(Action::Save(Box::new(SaveItem::Container {
                            dir: self.target.dir.clone(),
                            is_collection: self.target.is_collection,
                            meta: self.draft.clone(),
                        })));
                        self.open = false;
                    }
                    if ui.button("Delete…").clicked() {
                        actions.push(Action::Confirm {
                            text: format!(
                                "Delete {} \"{}\" and every request in it?",
                                kind.to_lowercase(),
                                self.draft.name
                            ),
                            item: Box::new(SaveItem::DeleteContainer(self.target.dir.clone())),
                        });
                        self.open = false;
                    }
                });
            });
        self.open = open && self.open;
    }
}
