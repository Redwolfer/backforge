//! Postman import: read the file, move every literal credential into the
//! vault, then hand the result to the `bf-store` thread to write. Nothing
//! secret reaches a workspace file (CLAUDE.md, ADR-004).

use std::path::Path;

use bf_core::{Environment, SecretValue, VarValue};
use bf_import::{
    ImportedCollection, ImportedEnvironment, ImportedFolder, ImportedNode, PostmanFile,
};
use bf_secrets::{SecretKind, VaultHandle};
use zeroize::Zeroizing;

/// Postman exports are small; anything bigger is not one.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// Runs on the `bf-store` thread after it checked that a workspace is
/// open; vault calls block on the runtime handle.
pub(crate) fn postman(
    root: &Path,
    path: &Path,
    vault: Option<&VaultHandle>,
    rt: &tokio::runtime::Handle,
) -> Result<(String, Vec<String>), String> {
    let text = read(path)?;
    let parsed = bf_import::parse_postman(&text).map_err(|e| format!("Import failed: {e}"))?;
    drop(text);
    let plan = match parsed {
        PostmanFile::Collection(mut c) => {
            rt.block_on(vault_collection(&mut c, vault))?;
            Plan::Collection(Box::new(c))
        }
        PostmanFile::Environment(mut e) => {
            rt.block_on(vault_environment(&mut e, vault))?;
            Plan::Environment(e)
        }
        PostmanFile::Globals(mut e) => {
            rt.block_on(vault_environment(&mut e, vault))?;
            Plan::Globals(e)
        }
    };
    write(root, plan).map_err(|e| format!("Import failed: {e}"))
}

enum Plan {
    Collection(Box<ImportedCollection>),
    Environment(ImportedEnvironment),
    Globals(ImportedEnvironment),
}

fn read(path: &Path) -> Result<String, String> {
    let meta =
        std::fs::metadata(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))?;
    if meta.len() > MAX_FILE {
        return Err(format!(
            "{} is larger than 64 MB; not a Postman export",
            path.display()
        ));
    }
    std::fs::read_to_string(path).map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

fn locked(n: usize) -> String {
    format!(
        "The file has {n} credential(s). Unlock or set up the vault first, then import again \
         (credentials are never written to workspace files)."
    )
}

async fn vault_collection(
    c: &mut ImportedCollection,
    vault: Option<&VaultHandle>,
) -> Result<(), String> {
    let collection = c.root.meta.name.clone();
    let slots = c.auth_secrets_mut();
    if slots.is_empty() {
        return Ok(());
    }
    let vault = vault.ok_or_else(|| locked(slots.len()))?;
    for (label, slot) in slots {
        let SecretValue::Plain(text) = slot else {
            continue;
        };
        let value = Zeroizing::new(std::mem::take(text));
        let id = vault
            .insert(SecretKind::Token, format!("Postman: {label}"), value)
            .await
            .map_err(|e| format!("Vault: {e}"))?;
        *slot = SecretValue::Ref { secret: id };
    }
    tracing::info!(collection = %collection, "collection credentials stored in the vault");
    Ok(())
}

async fn vault_environment(
    e: &mut ImportedEnvironment,
    vault: Option<&VaultHandle>,
) -> Result<(), String> {
    let rows: Vec<usize> = e
        .secret_rows
        .iter()
        .copied()
        .filter(|&i| {
            matches!(e.variables.get(i).map(|v| &v.value), Some(VarValue::Plain { value }) if !value.is_empty())
        })
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let vault = vault.ok_or_else(|| locked(rows.len()))?;
    for i in rows {
        let var = &mut e.variables[i];
        let VarValue::Plain { value } = &mut var.value else {
            continue;
        };
        let secret = Zeroizing::new(std::mem::take(value));
        let id = vault
            .insert(
                SecretKind::Token,
                format!("Postman: {} / {}", e.name, var.key),
                secret,
            )
            .await
            .map_err(|e| format!("Vault: {e}"))?;
        var.value = VarValue::Secret { secret: id };
    }
    Ok(())
}

/// Writes the plan into the workspace at `root`; returns a summary.
fn write(root: &Path, plan: Plan) -> Result<(String, Vec<String>), bf_store::Error> {
    match plan {
        Plan::Collection(c) => {
            let name = c.root.meta.name.clone();
            let node = bf_store::create_collection(root, &name)?;
            write_folder(&node.dir, true, c.root)?;
            Ok((
                format!(
                    "Imported collection \"{name}\" ({} requests)",
                    c.request_count
                ),
                c.notes,
            ))
        }
        Plan::Environment(e) => {
            let mut env = Environment::new(if e.name.trim().is_empty() {
                "Imported environment"
            } else {
                e.name.trim()
            });
            env.variables = e.variables;
            bf_store::save_environment(root, &env, None)?;
            Ok((format!("Imported environment \"{}\"", env.name), Vec::new()))
        }
        Plan::Globals(e) => {
            let path = root.join(bf_store::GLOBALS_FILE);
            let mut globals: bf_core::Globals = if path.exists() {
                bf_store::read_json(&path)?
            } else {
                bf_core::Globals::default()
            };
            let mut replaced = 0;
            for var in e.variables {
                match globals.variables.iter_mut().find(|g| g.key == var.key) {
                    Some(existing) => {
                        *existing = var;
                        replaced += 1;
                    }
                    None => globals.variables.push(var),
                }
            }
            bf_store::save_globals(root, &globals)?;
            let notes = if replaced > 0 {
                vec![format!("{replaced} existing global(s) replaced")]
            } else {
                Vec::new()
            };
            Ok(("Imported globals".into(), notes))
        }
    }
}

fn write_folder(
    dir: &Path,
    is_collection: bool,
    folder: ImportedFolder,
) -> Result<(), bf_store::Error> {
    bf_store::save_container(dir, is_collection, &folder.meta)?;
    for child in folder.children {
        match child {
            ImportedNode::Folder(f) => {
                let node = bf_store::create_folder(dir, &f.meta.name)?;
                write_folder(&node.dir, false, f)?;
            }
            ImportedNode::Request(r) => {
                bf_store::save_request(dir, &r, None)?;
            }
        }
    }
    Ok(())
}
