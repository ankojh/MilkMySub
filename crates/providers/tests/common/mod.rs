#![allow(dead_code)]
use mms_domain::ProviderId::{ClaudeCode, Codex, OpenCode};
use mms_providers::{Catalog, Found, Search};
use std::{
    env::consts::EXE_SUFFIX,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

/// A home directory whose path has spaces and non-ASCII characters.
pub struct Home {
    _root: TempDir,
    pub path: PathBuf,
}

impl Home {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let path = real(root.path()).join("Zoë & 王 (home)");
        fs::create_dir(&path).unwrap();
        Self { _root: root, path }
    }

    pub fn search(&self) -> Search {
        Search::in_home(&self.path)
    }

    pub fn catalog(&self) -> Catalog {
        Catalog::new(self.search())
    }

    /// Install a fake CLI under the home directory.
    pub fn install(&self, file: &str) -> PathBuf {
        let path = self.path.join(format!("{file}{EXE_SUFFIX}"));
        install(&path);
        path
    }
}

pub fn real(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap()
}

pub fn install(path: &Path) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let fake = env!("CARGO_BIN_EXE_mms-fake-cli");
    // Copy in another process. A test that starts a CLI at this moment would
    // otherwise inherit the open file, and Linux refuses to run it as busy.
    #[cfg(unix)]
    {
        let mut copy = std::process::Command::new("cp");
        assert!(copy.arg(fake).arg(path).status().unwrap().success());
    }
    #[cfg(windows)]
    fs::copy(fake, path).unwrap();
}

/// How many times the fake CLI at this path was started.
pub fn starts(cli: &Path) -> usize {
    fs::read(cli.with_extension("ran")).map_or(0, |ran| ran.len())
}

/// Every provider, one after the other.
pub fn discover(catalog: &Catalog, cancelled: &(dyn Fn() -> bool + Sync)) -> Vec<Found> {
    [Codex, ClaudeCode, OpenCode]
        .into_iter()
        .flat_map(|provider| catalog.discover(provider, cancelled))
        .collect()
}

/// Keep the real route checks in the loop without changing the environment
/// of other tests running in parallel. Route tests add one variable back.
fn route_names() -> impl Iterator<Item = std::ffi::OsString> {
    std::env::vars_os().map(|(name, _)| name).filter(|name| {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        [
            "CLAUDE_",
            "ANTHROPIC_",
            "CODEX_",
            "OPENAI_",
            "OPENCODE_",
            "AZURE_OPENAI_",
        ]
        .iter()
        .any(|prefix| upper.starts_with(prefix))
            || upper.ends_with("_API_KEY")
            || matches!(
                upper.as_str(),
                "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NODE_EXTRA_CA_CERTS"
            )
    })
}

pub fn clean_start_test() -> std::process::Command {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child
        .arg("--exact")
        .arg(std::thread::current().name().unwrap());
    for name in route_names() {
        child.env_remove(name);
    }
    child
}

/// Run this test in a clean child only when the caller has provider variables.
pub fn ran_in_child() -> bool {
    if route_names().next().is_none() {
        return false;
    }
    let result = clean_start_test().output().unwrap();
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        result.status.success() && stdout.contains("1 passed"),
        "{stdout}{}",
        String::from_utf8_lossy(&result.stderr)
    );
    true
}
