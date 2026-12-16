//! Workspace folder: load the whole tree, save single items.
//! Layout: `docs/architecture/DATABASE_SCHEMA.md` section 1.
//!
//! Loading is forgiving: a broken or too-new file becomes a [`LoadProblem`]
//! and the rest of the workspace still opens (useful after a bad git merge).

use std::fs;
use std::path::{Path, PathBuf};

use bf_core::{Container, Environment, Globals, Id, Request, WorkspaceFile, check_format_version};
use serde::de::DeserializeOwned;

use crate::Error;
use crate::files::{read_json, slug, write_json};

pub const WORKSPACE_FILE: &str = "backforge.workspace.json";
pub const GLOBALS_FILE: &str = "globals.json";
pub const COLLECTIONS_DIR: &str = "collections";
pub const ENVIRONMENTS_DIR: &str = "environments";
pub const CONNECTIONS_DIR: &str = "connections";
pub const COLLECTION_FILE: &str = "_collection.json";
pub const FOLDER_FILE: &str = "_folder.json";
pub const REQUEST_EXT: &str = ".request.json";
pub const ENVIRONMENT_EXT: &str = ".environment.json";

/// A file that could not be loaded. The UI lists these; nothing is deleted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadProblem {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RequestNode {
    pub path: PathBuf,
    pub request: Request,
}

/// A collection root (`is_collection`) or a folder, with its children in
/// display order.
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerNode {
    pub dir: PathBuf,
    pub is_collection: bool,
    pub meta: Container,
    pub children: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Folder(ContainerNode),
    Request(RequestNode),
}

impl Node {
    pub fn id(&self) -> Id {
        match self {
            Node::Folder(f) => f.meta.id,
            Node::Request(r) => r.request.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Node::Folder(f) => &f.meta.name,
            Node::Request(r) => &r.request.name,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EnvironmentFile {
    pub path: PathBuf,
    pub environment: Environment,
}

/// A loaded workspace folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace {
    pub root: PathBuf,
    pub file: WorkspaceFile,
    pub globals: Globals,
    pub environments: Vec<EnvironmentFile>,
    pub collections: Vec<ContainerNode>,
    pub problems: Vec<LoadProblem>,
}

impl Workspace {
    /// Creates a new workspace in `root` (which may already exist, for
    /// example a git checkout) and returns it loaded.
    pub fn create(root: &Path, name: &str) -> Result<Self, Error> {
        let file_path = root.join(WORKSPACE_FILE);
        if file_path.exists() {
            return Err(Error::AlreadyExists(file_path));
        }
        for dir in [COLLECTIONS_DIR, ENVIRONMENTS_DIR, CONNECTIONS_DIR] {
            let d = root.join(dir);
            fs::create_dir_all(&d).map_err(|e| Error::io(&d, e))?;
        }
        write_json(&root.join(GLOBALS_FILE), &Globals::default())?;
        write_json(&file_path, &WorkspaceFile::new(name))?;
        Self::open(root)
    }

    /// Loads the workspace. Only a missing or unreadable workspace file is
    /// an error; anything else becomes a [`LoadProblem`].
    pub fn open(root: &Path) -> Result<Self, Error> {
        let file: WorkspaceFile = read_json(&root.join(WORKSPACE_FILE))?;
        check_format_version(file.format_version).map_err(|e| Error::Json {
            path: root.join(WORKSPACE_FILE),
            message: e.to_string(),
        })?;
        let mut problems = Vec::new();

        let globals_path = root.join(GLOBALS_FILE);
        let globals = if globals_path.exists() {
            load_versioned::<Globals>(&globals_path, |g| g.format_version, &mut problems)
                .unwrap_or_default()
        } else {
            Globals::default()
        };

        let mut environments = Vec::new();
        for path in files_with_suffix(&root.join(ENVIRONMENTS_DIR), ENVIRONMENT_EXT, &mut problems)
        {
            if let Some(environment) =
                load_versioned::<Environment>(&path, |e| e.format_version, &mut problems)
            {
                environments.push(EnvironmentFile { path, environment });
            }
        }
        environments.sort_by_key(|e| e.environment.name.to_lowercase());

        let mut collections = Vec::new();
        for dir in subdirs(&root.join(COLLECTIONS_DIR), &mut problems) {
            if dir.join(COLLECTION_FILE).exists() {
                if let Some(node) = load_container(&dir, true, &mut problems) {
                    collections.push(node);
                }
            } else {
                problems.push(LoadProblem {
                    path: dir,
                    message: format!("folder has no {COLLECTION_FILE}"),
                });
            }
        }
        collections.sort_by_key(|c| c.meta.name.to_lowercase());

        Ok(Self {
            root: root.to_owned(),
            file,
            globals,
            environments,
            collections,
            problems,
        })
    }
}

fn load_versioned<T: DeserializeOwned>(
    path: &Path,
    version: impl Fn(&T) -> u32,
    problems: &mut Vec<LoadProblem>,
) -> Option<T> {
    let result = read_json::<T>(path).and_then(|v| {
        check_format_version(version(&v))
            .map(|()| v)
            .map_err(|e| Error::Json {
                path: path.to_owned(),
                message: e.to_string(),
            })
    });
    match result {
        Ok(v) => Some(v),
        Err(e) => {
            problems.push(LoadProblem {
                path: path.to_owned(),
                message: e.to_string(),
            });
            None
        }
    }
}

fn load_container(
    dir: &Path,
    is_collection: bool,
    problems: &mut Vec<LoadProblem>,
) -> Option<ContainerNode> {
    let meta_file = dir.join(if is_collection {
        COLLECTION_FILE
    } else {
        FOLDER_FILE
    });
    let meta = load_versioned::<Container>(&meta_file, |c| c.format_version, problems)?;

    let mut children = Vec::new();
    for path in files_with_suffix(dir, REQUEST_EXT, problems) {
        if let Some(request) = load_versioned::<Request>(&path, |r| r.format_version, problems) {
            children.push(Node::Request(RequestNode { path, request }));
        }
    }
    for sub in subdirs(dir, problems) {
        if sub.join(FOLDER_FILE).exists() {
            if let Some(node) = load_container(&sub, false, problems) {
                children.push(Node::Folder(node));
            }
        } else {
            problems.push(LoadProblem {
                path: sub,
                message: format!("folder has no {FOLDER_FILE}"),
            });
        }
    }
    // Listed ids first, in `order`; the rest by name.
    children.sort_by_key(|n| {
        let pos = meta.order.iter().position(|id| *id == n.id());
        (pos.unwrap_or(usize::MAX), n.name().to_lowercase())
    });

    Some(ContainerNode {
        dir: dir.to_owned(),
        is_collection,
        meta,
        children,
    })
}

fn read_dir_sorted(dir: &Path, problems: &mut Vec<LoadProblem>) -> Vec<PathBuf> {
    match fs::read_dir(dir) {
        Ok(rd) => {
            let mut v: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            v.sort();
            v
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            problems.push(LoadProblem {
                path: dir.to_owned(),
                message: e.to_string(),
            });
            Vec::new()
        }
    }
}

fn files_with_suffix(dir: &Path, suffix: &str, problems: &mut Vec<LoadProblem>) -> Vec<PathBuf> {
    read_dir_sorted(dir, problems)
        .into_iter()
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(suffix))
        })
        .collect()
}

fn subdirs(dir: &Path, problems: &mut Vec<LoadProblem>) -> Vec<PathBuf> {
    read_dir_sorted(dir, problems)
        .into_iter()
        .filter(|p| {
            p.is_dir()
                && !p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
        })
        .collect()
}

/// `dir/<stem><ext>`, adding `-2`, `-3`, ... if that path is taken by
/// something other than `current`.
fn unique_path(dir: &Path, stem: &str, ext: &str, current: Option<&Path>) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}{ext}")
        } else {
            format!("{stem}-{n}{ext}")
        };
        let candidate = dir.join(name);
        if Some(candidate.as_path()) == current || !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Saves a request into `parent_dir` (a collection or folder directory).
/// The file name follows the request name; when the name changes, the old
/// file (`current_path`) is removed. Returns the path written.
pub fn save_request(
    parent_dir: &Path,
    request: &Request,
    current_path: Option<&Path>,
) -> Result<PathBuf, Error> {
    let path = unique_path(parent_dir, &slug(&request.name), REQUEST_EXT, current_path);
    write_json(&path, request)?;
    if let Some(old) = current_path
        && old != path
        && old.exists()
    {
        fs::remove_file(old).map_err(|e| Error::io(old, e))?;
    }
    Ok(path)
}

/// Creates a new collection under `collections/`.
pub fn create_collection(ws_root: &Path, name: &str) -> Result<ContainerNode, Error> {
    let parent = ws_root.join(COLLECTIONS_DIR);
    let dir = unique_path(&parent, &slug(name), "", None);
    let meta = Container::new(name, true);
    write_json(&dir.join(COLLECTION_FILE), &meta)?;
    Ok(ContainerNode {
        dir,
        is_collection: true,
        meta,
        children: Vec::new(),
    })
}

/// Creates a folder inside a collection or folder directory. The caller
/// adds its id to the parent's `order` and saves the parent.
pub fn create_folder(parent_dir: &Path, name: &str) -> Result<ContainerNode, Error> {
    let dir = unique_path(parent_dir, &slug(name), "", None);
    let meta = Container::new(name, false);
    write_json(&dir.join(FOLDER_FILE), &meta)?;
    Ok(ContainerNode {
        dir,
        is_collection: false,
        meta,
        children: Vec::new(),
    })
}

/// Writes a container's metadata (`_collection.json` or `_folder.json`).
/// If the name changed, the directory is renamed to match; returns the
/// directory in use afterwards.
pub fn save_container(
    node_dir: &Path,
    is_collection: bool,
    meta: &Container,
) -> Result<PathBuf, Error> {
    let parent = node_dir
        .parent()
        .ok_or_else(|| Error::io(node_dir, std::io::ErrorKind::InvalidInput.into()))?;
    let dir = unique_path(parent, &slug(&meta.name), "", Some(node_dir));
    if dir != node_dir {
        fs::rename(node_dir, &dir).map_err(|e| Error::io(node_dir, e))?;
    }
    let file = if is_collection {
        COLLECTION_FILE
    } else {
        FOLDER_FILE
    };
    write_json(&dir.join(file), meta)?;
    Ok(dir)
}

/// Saves an environment under `environments/`, renaming the file with the
/// environment name. Returns the path written.
pub fn save_environment(
    ws_root: &Path,
    env: &Environment,
    current_path: Option<&Path>,
) -> Result<PathBuf, Error> {
    let dir = ws_root.join(ENVIRONMENTS_DIR);
    let path = unique_path(&dir, &slug(&env.name), ENVIRONMENT_EXT, current_path);
    write_json(&path, env)?;
    if let Some(old) = current_path
        && old != path
        && old.exists()
    {
        fs::remove_file(old).map_err(|e| Error::io(old, e))?;
    }
    Ok(path)
}

pub fn save_globals(ws_root: &Path, globals: &Globals) -> Result<(), Error> {
    write_json(&ws_root.join(GLOBALS_FILE), globals)
}

pub fn save_workspace_file(ws_root: &Path, file: &WorkspaceFile) -> Result<(), Error> {
    write_json(&ws_root.join(WORKSPACE_FILE), file)
}

/// Deletes one request or environment file.
pub fn delete_file(path: &Path) -> Result<(), Error> {
    fs::remove_file(path).map_err(|e| Error::io(path, e))
}

/// Deletes a folder or collection directory with everything in it. Only
/// directories that contain `_folder.json` or `_collection.json` are
/// accepted, so a wrong path cannot remove unrelated data.
pub fn delete_container(dir: &Path) -> Result<(), Error> {
    if !dir.join(FOLDER_FILE).exists() && !dir.join(COLLECTION_FILE).exists() {
        return Err(Error::NotAContainer(dir.to_owned()));
    }
    fs::remove_dir_all(dir).map_err(|e| Error::io(dir, e))
}
