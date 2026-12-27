//! Where CLIs may be found, and which of those places are trusted.
use mms_domain::ProviderId;
use std::{
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Trust {
    /// A known install location.
    Familiar,
    /// Runs only after the user confirms the resolved path.
    Unfamiliar,
    /// Never runs: a project folder, the current folder, or writable by anyone.
    Unsafe,
}

/// Search inputs, captured once. Shell startup files are never read, so a
/// desktop session with a short PATH relies on the known install folders.
#[derive(Clone, Debug)]
pub struct Search {
    pub path: Option<OsString>,
    pub home: PathBuf,
    pub current_dir: Option<PathBuf>,
    /// Known folders to search after PATH.
    pub folders: Vec<PathBuf>,
    /// Install roots. A CLI and its link target must both be inside one.
    pub roots: Vec<PathBuf>,
}

pub(crate) fn command_name(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Codex => "codex",
        ProviderId::ClaudeCode => "claude",
        ProviderId::OpenCode => "opencode",
    }
}

/// Node version managers keep one folder per version. Newest first.
fn versions(parent: &Path, bin: &str) -> Vec<PathBuf> {
    let mut found: Vec<_> = fs::read_dir(parent)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    found.sort_by_cached_key(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let parts = name.trim_start_matches('v').split('.');
        std::cmp::Reverse(parts.map(|n| n.parse().unwrap_or(0)).collect::<Vec<u32>>())
    });
    found.into_iter().map(|path| path.join(bin)).collect()
}

impl Search {
    pub fn system() -> Self {
        let home = env::home_dir().unwrap_or_default();
        let mut search = Self::in_home(&home);
        search.path = env::var_os("PATH");
        search.current_dir = env::current_dir().ok();
        search.add_system();
        search
    }

    /// Only the known folders of one home directory.
    pub fn in_home(home: &Path) -> Self {
        let mut search = Self {
            path: None,
            home: home.into(),
            current_dir: None,
            folders: vec![],
            roots: vec![],
        };
        if home.is_absolute() {
            search.add_home();
        }
        search
    }

    fn add(&mut self, base: &Path, roots: &[&str], folders: &[&str]) {
        self.roots.extend(roots.iter().map(|p| base.join(p)));
        self.folders.extend(folders.iter().map(|p| base.join(p)));
    }

    #[cfg(unix)]
    fn add_home(&mut self) {
        let home = self.home.clone();
        self.add(
            &home,
            &[
                ".local",
                ".claude/local",
                ".codex",
                ".opencode",
                ".npm-global",
                ".nvm",
                ".fnm",
                ".volta",
                ".bun",
                ".asdf",
                ".cargo",
                ".nix-profile",
                "Library/pnpm",
                "Library/Application Support/fnm",
            ],
            &[
                ".local/bin",
                ".claude/local",
                ".opencode/bin",
                ".npm-global/bin",
                ".volta/bin",
                ".bun/bin",
                ".local/share/pnpm",
                ".local/share/pnpm/bin",
                "Library/pnpm",
                "Library/pnpm/bin",
                ".local/share/mise/shims",
                ".asdf/shims",
                ".cargo/bin",
                ".nix-profile/bin",
            ],
        );
        for (parent, bin) in [
            (".nvm/versions/node", "bin"),
            (".local/share/mise/installs/node", "bin"),
            (".local/share/fnm/node-versions", "installation/bin"),
            (".fnm/node-versions", "installation/bin"),
            (
                "Library/Application Support/fnm/node-versions",
                "installation/bin",
            ),
        ] {
            self.folders.extend(versions(&home.join(parent), bin));
        }
    }

    #[cfg(unix)]
    fn add_system(&mut self) {
        self.add(
            Path::new("/"),
            &[
                "opt",
                "usr",
                "bin",
                "snap",
                "nix",
                "run/current-system",
                "home/linuxbrew/.linuxbrew",
            ],
            &[
                "opt/homebrew/bin",
                "usr/local/bin",
                "home/linuxbrew/.linuxbrew/bin",
                "usr/bin",
                "bin",
                "snap/bin",
                "run/current-system/sw/bin",
                "nix/var/nix/profiles/default/bin",
            ],
        );
    }

    #[cfg(windows)]
    fn add_home(&mut self) {
        let home = self.home.clone();
        self.add(
            &home,
            &[".local", ".codex", ".opencode", ".bun", ".cargo", "scoop"],
            &[
                ".local/bin",
                ".opencode/bin",
                ".bun/bin",
                ".cargo/bin",
                "scoop/shims",
            ],
        );
        self.add_app_data(&home.join("AppData/Roaming"), &home.join("AppData/Local"));
    }

    #[cfg(windows)]
    fn add_app_data(&mut self, roaming: &Path, local: &Path) {
        self.add(roaming, &["npm", "nvm", "fnm"], &["npm"]);
        self.add(
            local,
            &["pnpm", "Volta", "Programs", "Microsoft/WinGet"],
            &[
                "pnpm",
                "pnpm/bin",
                "Volta/bin",
                "Microsoft/WinGet/Links",
                "Programs/OpenAI/Codex/bin",
            ],
        );
        self.folders
            .extend(versions(&roaming.join("fnm/node-versions"), "installation"));
    }

    #[cfg(windows)]
    fn add_system(&mut self) {
        let var = |name| {
            env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        // Folder redirection can move these out of the profile.
        if let (Some(roaming), Some(local)) = (var("APPDATA"), var("LOCALAPPDATA")) {
            self.add_app_data(&roaming, &local);
        }
        for name in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(base) = var(name) {
                self.add(&base, &[""], &["nodejs", "WinGet/Links"]);
            }
        }
        if let Some(base) = var("ProgramData") {
            self.add(&base, &["chocolatey"], &["chocolatey/bin"]);
        }
        if let Some(base) = var("SystemRoot") {
            self.add(&base, &["System32"], &[]);
        }
    }

    /// PATH first, so the order matches the user's terminal when it is known.
    /// Relative and empty entries would depend on the current folder.
    pub(crate) fn all_folders(&self) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = vec![];
        let path = self.path.iter().flat_map(env::split_paths);
        for folder in path.chain(self.folders.iter().cloned()) {
            if folder.is_absolute() && !all.contains(&folder) {
                all.push(folder);
            }
        }
        all
    }

    /// Judge the folder a CLI was found in and the file it resolves to.
    pub(crate) fn trust(&self, folder: &Path, target: &Path) -> Trust {
        let Ok(folder) = dunce::canonicalize(folder) else {
            return Trust::Unsafe;
        };
        let target_folder = target.parent().unwrap_or(target);
        let places = [folder.as_path(), target_folder].map(|place| self.trust_folder(place));
        if places.contains(&Trust::Unsafe) || writable_by_anyone(&[&folder, target_folder, target])
        {
            Trust::Unsafe
        } else if places == [Trust::Familiar; 2] && !self.foreign_owner(target) {
            Trust::Familiar
        } else {
            Trust::Unfamiliar
        }
    }

    fn trust_folder(&self, folder: &Path) -> Trust {
        let roots: Vec<_> = self
            .roots
            .iter()
            .filter_map(|root| dunce::canonicalize(root).ok())
            .collect();
        let home = dunce::canonicalize(&self.home).unwrap_or_else(|_| self.home.clone());
        if let Some(current) = self
            .current_dir
            .as_ref()
            .and_then(|p| dunce::canonicalize(p).ok())
        {
            // Desktop sessions often start in `/` or home. Those hold every
            // install root, so only the folder itself is off limits there.
            let session_default = home.starts_with(&current);
            if folder == current || (folder.starts_with(&current) && !session_default) {
                return Trust::Unsafe;
            }
        }
        if roots.iter().any(|root| folder.starts_with(root)) {
            return Trust::Familiar;
        }
        if in_project(folder, &home) {
            return Trust::Unsafe;
        }
        Trust::Unfamiliar
    }

    #[cfg(unix)]
    fn foreign_owner(&self, file: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let owner = |path: &Path| path.metadata().map(|m| m.uid());
        match (owner(file), owner(&self.home)) {
            (Ok(0), _) => false,
            (Ok(file), Ok(user)) => file != user,
            _ => true,
        }
    }
    #[cfg(windows)]
    fn foreign_owner(&self, _: &Path) -> bool {
        false
    }
}

/// A package's own manifest inside `node_modules` does not make it a project.
/// The folder that holds `node_modules` might be one.
fn in_project(folder: &Path, home: &Path) -> bool {
    const MARKERS: [&str; 6] = [
        ".git",
        ".hg",
        ".jj",
        "package.json",
        "Cargo.toml",
        "pyproject.toml",
    ];
    let start = folder
        .ancestors()
        .filter(|p| p.file_name().is_some_and(|name| name == "node_modules"))
        .last()
        .and_then(Path::parent)
        .unwrap_or(folder);
    start
        .ancestors()
        .take_while(|p| *p != home && p.parent().is_some())
        .any(|p| MARKERS.iter().any(|marker| p.join(marker).exists()))
}

#[cfg(unix)]
fn writable_by_anyone(paths: &[&Path]) -> bool {
    use std::os::unix::fs::PermissionsExt;
    paths.iter().any(|path| {
        path.metadata()
            .map_or(true, |m| m.permissions().mode() & 0o002 != 0)
    })
}
/// Windows has no mode bits. Only the known folders and confirmation apply.
#[cfg(windows)]
fn writable_by_anyone(_: &[&Path]) -> bool {
    false
}
