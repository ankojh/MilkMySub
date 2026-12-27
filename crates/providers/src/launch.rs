//! Turns a file found on disk into a program and arguments. No shell is
//! involved: a Windows wrapper is read, checked and replaced by its target.
use crate::search::{Search, Trust};
use mms_domain::{JobPermission, Permission, ProviderId};
use serde::Serialize;
use std::{
    env,
    ffi::OsString,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Native,
    /// A Node script, run through a separately resolved `node`.
    Node,
    /// A script with its own interpreter line, such as a version manager shim.
    Script,
}

/// Changes when a file is replaced, even by one of the same size.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Fingerprint(u64, Option<SystemTime>, [i64; 3]);

pub(crate) fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let meta = path.metadata().ok().filter(|m| m.is_file())?;
    #[cfg(unix)]
    let extra = {
        use std::os::unix::fs::MetadataExt;
        [meta.ino() as i64, meta.ctime(), meta.ctime_nsec()]
    };
    #[cfg(windows)]
    let extra = {
        // Windows gives a file recreated under the same name its old creation
        // time, and copying keeps the modified time. The index does change.
        let file = File::open(path).ok()?;
        let info = winapi_util::file::information(&file).ok()?;
        [
            info.creation_time()? as i64,
            info.file_index() as i64,
            info.volume_serial_number() as i64,
        ]
    };
    Some(Fingerprint(meta.len(), meta.modified().ok(), extra))
}

/// A checked CLI. Only the catalog creates one.
#[derive(Clone, Debug)]
pub struct Executable {
    pub(crate) provider: ProviderId,
    pub(crate) kind: Kind,
    /// The file that identifies this installation, with every link resolved.
    pub(crate) resolved: PathBuf,
    pub(crate) program: PathBuf,
    pub(crate) script: Option<PathBuf>,
    pub(crate) path: OsString,
    pub(crate) files: Vec<(PathBuf, Fingerprint)>,
    pub(crate) version: Option<String>,
    pub(crate) permission: Permission,
    pub(crate) job_permission: JobPermission,
}

impl Executable {
    pub fn provider(&self) -> ProviderId {
        self.provider
    }
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }
    pub fn resolved(&self) -> &Path {
        &self.resolved
    }
    /// For tests with a fake CLI. The app itself has no permission to pass
    /// other than the one this already holds.
    pub fn with_permission(self, permission: Permission) -> Self {
        Self { permission, ..self }
    }
    /// The same for a queued task, which needs both.
    pub fn with_job_permission(self, job_permission: JobPermission) -> Self {
        Self {
            job_permission,
            ..self
        }
    }
    pub(crate) fn unchanged(&self) -> bool {
        self.files
            .iter()
            .all(|(path, seen)| fingerprint(path).as_ref() == Some(seen))
    }
}

/// Why a file that looks like a CLI cannot run.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Problem {
    /// A wrapper or script this version does not recognize.
    UnknownWrapper,
    /// The CLI needs Node and no trusted copy was found.
    NodeMissing,
}

enum Target {
    Native(PathBuf),
    Node(PathBuf),
    Script(PathBuf),
}

fn head(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = vec![];
    File::open(path)
        .ok()?
        .take(16 * 1024)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn target(file: &Path) -> Option<Target> {
    let bytes = head(file)?;
    let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    if cfg!(windows) || extension.eq_ignore_ascii_case("cmd") {
        if extension.eq_ignore_ascii_case("exe") {
            return Some(Target::Native(file.into()));
        }
        let (relative, node) = parse_cmd_shim(std::str::from_utf8(&bytes).ok()?)?;
        let path = dunce::canonicalize(file.parent()?.join(relative)).ok()?;
        return Some(if node {
            Target::Node(path)
        } else {
            Target::Native(path)
        });
    }
    let Some(line) = bytes.strip_prefix(b"#!") else {
        return Some(Target::Native(file.into()));
    };
    let line = std::str::from_utf8(line.split(|b| *b == b'\n').next()?).ok()?;
    let words: Vec<_> = line.split_whitespace().collect();
    match words[..] {
        ["/usr/bin/env", "node"] => Some(Target::Node(file.into())),
        [interpreter, ..] if interpreter.starts_with('/') => Some(Target::Script(file.into())),
        _ => None,
    }
}

/// Reads the wrappers written by npm (cmd-shim) and pnpm. Returns the target
/// relative to the wrapper, and whether Node runs it. Each launch line must
/// name the same target and pass the arguments through untouched.
fn parse_cmd_shim(text: &str) -> Option<(PathBuf, bool)> {
    const HERE: [&str; 2] = ["%dp0%\\", "%~dp0\\"];
    let relative = |token: &str| {
        let rest = HERE.iter().find_map(|here| token.strip_prefix(here))?;
        (!rest.contains(['%', '"', ':', '&', '|', '<', '>', '^'])).then(|| rest.to_owned())
    };
    let mut found = None;
    for line in text.lines().filter(|line| line.contains("%*")) {
        let line = line.trim().strip_suffix("%*")?.trim_end();
        // npm hides cmd.exe's "Terminate batch job" prompt with this prefix.
        let line = line
            .strip_prefix("endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & ")
            .unwrap_or(line)
            .trim_start_matches('@');
        let (before, last) = line.strip_suffix('"')?.rsplit_once('"')?;
        let target = relative(last)?;
        let node = match before.trim() {
            "" => false,
            "node" | "\"%dp0%\\node.exe\"" | "\"%~dp0\\node.exe\"" => true,
            "\"%_prog%\"" => {
                let programs: Vec<_> = text
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("SET \"_prog="))
                    .collect();
                if programs != ["%dp0%\\node.exe\"", "node\""] {
                    return None;
                }
                true
            }
            _ => return None,
        };
        if !node && !target.to_ascii_lowercase().ends_with(".exe") {
            return None;
        }
        let this = (target, node);
        if found.as_ref().is_some_and(|seen| *seen != this) {
            return None;
        }
        found = Some(this);
    }
    let (target, node) = found?;
    let separator = std::path::MAIN_SEPARATOR_STR;
    Some((target.replace('\\', separator).into(), node))
}

pub(crate) fn is_program(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    #[cfg(unix)]
    let runnable = {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    };
    #[cfg(windows)]
    let runnable = true;
    meta.is_file() && runnable
}

/// `beside` is the folder of the CLI itself, already judged with it.
fn find_node(search: &Search, beside: &Path) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    std::iter::once(beside.to_path_buf())
        .chain(search.all_folders())
        .find_map(|folder| {
            let found = folder.join(name);
            let node = dunce::canonicalize(&found).ok().filter(|n| is_program(n))?;
            let trust = search.trust(&folder, &node);
            let allowed = trust == Trust::Familiar || (folder == beside && trust != Trust::Unsafe);
            allowed.then_some(node)
        })
}

/// Commands a CLI may look up: its own folder, Node and the operating system.
fn child_path(folders: &[&Path]) -> OsString {
    let mut all: Vec<PathBuf> = folders.iter().map(|p| p.to_path_buf()).collect();
    if cfg!(windows) {
        if let Some(root) = env::var_os("SystemRoot").map(PathBuf::from) {
            all.extend([root.join("System32"), root]);
        }
    } else {
        all.extend(["/usr/bin", "/bin", "/usr/sbin", "/sbin"].map(PathBuf::from));
    }
    // A folder that cannot be listed (it holds a separator) is left out.
    all.retain(|p| env::join_paths([p]).is_ok());
    env::join_paths(all).unwrap_or_default()
}

pub(crate) enum Inspected {
    /// No such file, a stale link, or not a program.
    Absent,
    Unsafe,
    Broken(PathBuf, Problem),
    Usable(Box<Executable>, Trust),
}

impl Inspected {
    pub(crate) fn file(&self) -> Option<&Path> {
        match self {
            Self::Absent | Self::Unsafe => None,
            Self::Broken(file, _) => Some(file),
            Self::Usable(executable, _) => Some(&executable.resolved),
        }
    }
}

/// One program behind the commands of many tools. It picks the tool by the name
/// it is started with, which is lost once the link is resolved: it would then
/// answer in place of the CLI.
fn dispatches(file: &Path) -> bool {
    let name = file.file_stem().and_then(|name| name.to_str());
    matches!(name, Some("mise" | "volta-shim" | "snap"))
}

/// Resolve one file without running it.
pub(crate) fn inspect(search: &Search, provider: ProviderId, found: &Path) -> Inspected {
    resolve(search, provider, found).unwrap_or(Inspected::Absent)
}

fn resolve(search: &Search, provider: ProviderId, found: &Path) -> Option<Inspected> {
    let folder = found.parent()?;
    let file = dunce::canonicalize(found).ok().filter(|f| is_program(f))?;
    let mut trust = search.trust(folder, &file);
    if trust == Trust::Unsafe {
        return Some(Inspected::Unsafe);
    }
    let Some(target) = target(&file).filter(|_| !dispatches(&file)) else {
        return Some(Inspected::Broken(file, Problem::UnknownWrapper));
    };
    let (kind, resolved) = match target {
        Target::Native(path) => (Kind::Native, path),
        Target::Node(path) => (Kind::Node, path),
        Target::Script(path) => (Kind::Script, path),
    };
    if resolved != file {
        // A wrapper's target can lie elsewhere. Judge it as well.
        match search.trust(folder, &resolved) {
            Trust::Unsafe => return Some(Inspected::Unsafe),
            Trust::Unfamiliar => trust = Trust::Unfamiliar,
            Trust::Familiar => {}
        }
        if !resolved.is_file() {
            return None;
        }
    }
    let (program, script) = if kind == Kind::Node {
        let Some(node) = find_node(search, folder) else {
            return Some(Inspected::Broken(resolved, Problem::NodeMissing));
        };
        (node, Some(resolved.clone()))
    } else {
        (resolved.clone(), None)
    };
    let mut files = vec![];
    for path in [&file, &resolved, &program] {
        if !files.iter().any(|(seen, _)| seen == path) {
            files.push((path.clone(), fingerprint(path)?));
        }
    }
    let path = child_path(&[folder, program.parent()?]);
    let executable = Executable {
        provider,
        kind,
        resolved,
        program,
        script,
        path,
        files,
        version: None,
        permission: Permission::of(provider),
        job_permission: JobPermission::of(provider),
    };
    Some(Inspected::Usable(Box::new(executable), trust))
}

/// File names to try in each folder, in order.
pub(crate) fn file_names(name: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd")]
    } else {
        vec![name.into()]
    }
}

/// A working folder without project files or app data.
pub(crate) fn empty_folder() -> std::io::Result<tempfile::TempDir> {
    tempfile::Builder::new().prefix("milkmysub-").tempdir()
}

#[cfg(test)]
mod tests {
    use super::*;

    const NPM_NODE: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
    const NPM_EXE: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\"%dp0%\\node_modules\\opencode-ai\\bin\\opencode.exe\"   %*\r\n";
    const PNPM: &str = "@SETLOCAL\r\n@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\global\\5\\codex.js\" %*\r\n) ELSE (\r\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\r\n  node  \"%~dp0\\global\\5\\codex.js\" %*\r\n)\r\n";

    #[test]
    fn known_windows_wrappers_resolve_to_a_program_and_script() {
        let path = |parts: &[&str]| parts.iter().collect::<PathBuf>();
        assert_eq!(
            parse_cmd_shim(NPM_NODE),
            Some((
                path(&["node_modules", "@openai", "codex", "bin", "codex.js"]),
                true
            ))
        );
        assert_eq!(
            parse_cmd_shim(NPM_EXE),
            Some((
                path(&["node_modules", "opencode-ai", "bin", "opencode.exe"]),
                false
            ))
        );
        assert_eq!(
            parse_cmd_shim(PNPM),
            Some((path(&["global", "5", "codex.js"]), true))
        );
    }

    #[test]
    fn altered_windows_wrappers_are_refused() {
        for text in [
            String::new(),
            "@echo hello".into(),
            "calc.exe & \"%dp0%\\x.exe\" %*".into(),
            "\"%dp0%\\x.exe\" --inject %*".into(),
            "\"%dp0%\\x.exe\" %* & calc".into(),
            "\"%dp0%\\x.bat\" %*".into(),
            "\"%dp0%\\%EVIL%.exe\" %*".into(),
            "\"C:\\elsewhere\\x.exe\" %*".into(),
            NPM_NODE.replace("_prog=node", "_prog=other"),
            NPM_NODE.replace("\"%_prog%\" ", "\"%_prog%\" --require evil.js "),
            PNPM.replacen("codex.js", "other.js", 1),
        ] {
            assert_eq!(parse_cmd_shim(&text), None, "{text}");
        }
    }
}
