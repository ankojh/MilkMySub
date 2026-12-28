//! Adds the helper to the user's Claude Code status line, and removes it.
//!
//! Both happen only after a preview, and only while the settings are still
//! the ones that the preview showed. An edit replaces the bytes of one value
//! and leaves the rest of the file as it is.
use crate::{
    samples::{Samples, folder_id, write},
    values::local_id,
};
use mms_domain::ProviderId;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{Value, from_str, value::RawValue};
use std::{
    env, fmt, fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};
use uuid::Uuid;

/// Without the ending that Windows adds.
const HELPER: &str = "milkmysub-status-line";
/// An existing command reads the same input after the helper, and its output
/// is the only output. The line breaks keep a comment at its end harmless.
const START: &str = r#"mms=$(cat); { printf '%s\n' "$mms" | "#;
const MIDDLE: &str = "; } >/dev/null 2>&1; printf '%s\\n' \"$mms\" | {\n";
const END: &str = "\n}";

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Installed {
    No,
    Yes,
    /// The app was moved, or another copy added its own helper.
    Elsewhere,
    /// Someone put it into a command or file that the app does not edit.
    ByHand,
}

/// Why the app does not make the change itself.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Manual {
    /// An administrator sets the status line or the hooks.
    Managed,
    /// `disableAllHooks` also turns off the status line.
    Disabled,
    /// This build came without the helper.
    HelperMissing,
    /// The settings file is a link, so another tool may own it.
    Linked,
    ReadOnly,
    /// Not the JSON that the app expects.
    Unreadable,
    /// The status line is something other than a command.
    NotACommand,
    /// On Windows the command depends on the shell that Claude Code finds.
    WindowsShell,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Add,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refused {
    /// The settings are no longer the ones that were shown.
    Outdated,
    NotPossible,
    /// The file could not be written, and is as it was.
    Failed,
}

/// What the settings hold now, and what each change would leave there.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Setup {
    pub file: String,
    pub installed: Installed,
    pub current: Option<String>,
    /// The command after adding the helper, also for doing it by hand.
    pub with_helper: Option<String>,
    /// The command after removing it. None means no status line.
    pub without_helper: Option<String>,
    pub can_add: bool,
    pub can_remove: bool,
    pub problem: Option<Manual>,
    /// Names the shown content. A change needs it.
    pub shown: Uuid,
}

pub struct StatusLine {
    /// Claude Code's own configuration folder.
    folder: PathBuf,
    managed: PathBuf,
    helper: Option<PathBuf>,
    /// When set, `change(Change::Add, ..)` copies this binary into `helper`.
    /// Looking never creates a file.
    copy_from: Option<PathBuf>,
    /// Where the helper keeps limits.
    data: PathBuf,
    windows: bool,
    busy: Mutex<()>,
}

/// Where Claude Code keeps its settings. None when that depends on the folder
/// it was started in.
pub(crate) fn config_folder() -> Option<PathBuf> {
    match env::var_os("CLAUDE_CONFIG_DIR").filter(|folder| !folder.is_empty()) {
        Some(folder) => Some(PathBuf::from(folder)).filter(|folder| folder.is_absolute()),
        None => Some(env::home_dir()?.join(".claude")),
    }
}

fn managed_folder() -> &'static Path {
    if cfg!(windows) {
        Path::new(r"C:\Program Files\ClaudeCode")
    } else if cfg!(target_os = "macos") {
        Path::new("/Library/Application Support/ClaudeCode")
    } else {
        Path::new("/etc/claude-code")
    }
}

fn helper_file_name() -> String {
    format!("{HELPER}{}", env::consts::EXE_SUFFIX)
}

impl StatusLine {
    /// For the current user. The helper is next to the app. An AppImage gets
    /// another folder at each launch, so `moves` keeps a copy with a fixed path.
    pub fn system(app_data: &Path, moves: bool) -> Self {
        let app = env::current_exe().ok();
        let helper = app.map(|app| app.with_file_name(helper_file_name()));
        let helper = if moves {
            helper.map(|helper| keep(&helper, app_data))
        } else {
            helper
        };
        Self::new(
            &config_folder().unwrap_or_default(),
            managed_folder(),
            helper.as_deref(),
            app_data,
        )
    }

    /// For the CLI (`mms`), which serves as its own status line helper when
    /// copied to `cli-helper/milkmysub-status-line` inside `app_data`.
    /// Looking creates no files; only `change(Change::Add, ..)` copies it.
    pub fn for_cli(app_data: &Path) -> Self {
        let source = env::current_exe().ok();
        let helper = app_data.join("cli-helper").join(helper_file_name());
        let mut line = Self::new(
            &config_folder().unwrap_or_default(),
            managed_folder(),
            Some(&helper),
            app_data,
        );
        line.copy_from = source;
        line
    }

    pub fn new(folder: &Path, managed: &Path, helper: Option<&Path>, app_data: &Path) -> Self {
        Self {
            folder: folder.into(),
            managed: managed.into(),
            helper: helper.map(Into::into),
            copy_from: None,
            data: app_data.join("status-line"),
            windows: cfg!(windows),
            busy: Mutex::default(),
        }
    }

    /// Safe mode still honors administrator policy. Reject the whole policy
    /// directory, including links and unreadable paths. Only allow user
    /// settings checked with --setting-sources "" (docs/providers/claude-code.md).
    pub(crate) fn isolated_start(&self) -> bool {
        let absent = |path: &Path| matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound);
        if !self.folder.is_absolute()
            || !absent(&self.managed)
            || !absent(&self.folder.join("settings.local.json"))
        {
            return false;
        }
        let file = self.folder.join("settings.json");
        if absent(&file) {
            return true;
        }
        if !fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
            return false;
        }
        fs::read_to_string(file).is_ok_and(|text| {
            members(&text).is_some_and(|all| {
                all.iter().all(|item| {
                    matches!(
                        item.name.as_str(),
                        "statusLine"
                            | "hooks"
                            | "enabledPlugins"
                            | "$schema"
                            | "model"
                            | "permissions"
                            | "theme"
                            | "language"
                            | "editorMode"
                            | "spinnerTipsEnabled"
                            | "showTurnDuration"
                            | "verbose"
                            | "attribution"
                            | "respectGitignore"
                            | "outputStyle"
                            | "promptSuggestionEnabled"
                    )
                })
            })
        })
    }

    pub(crate) fn samples(&self) -> Samples {
        Samples::new(&self.data)
    }

    pub(crate) fn folder(&self) -> Uuid {
        folder_id(&self.folder)
    }

    /// Hold this while samples or settings change.
    pub(crate) fn lock(&self) -> MutexGuard<'_, ()> {
        self.busy.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether Claude Code runs a helper that writes for this app.
    pub fn runs(&self) -> bool {
        let (setup, settings) = self.plan();
        if matches!(setup.installed, Installed::Yes | Installed::ByHand) {
            return true;
        }
        let Some(ours) = settings.command.as_deref().and_then(ours) else {
            return false;
        };
        // A helper installed by another copy (such as the desktop app) still
        // writes here when its binary exists and targets this data folder.
        self.data.is_absolute()
            && Path::new(&ours.words[0]).is_file()
            && self
                .data
                .to_str()
                .is_some_and(|data| self.portable(data) == self.portable(&ours.words[1]))
    }

    pub fn look(&self) -> Setup {
        self.plan().0
    }

    /// Replaces the kept CLI helper copy if the running binary differs from it.
    /// Returns `Ok(true)` if the copy was replaced, `Ok(false)` if it already
    /// matched or no copy is managed.
    pub fn update_copy(&self) -> io::Result<bool> {
        let _busy = self.lock();
        let (Some(source), Some(app_data)) = (&self.copy_from, self.data.parent()) else {
            return Ok(false);
        };
        keep_in(source, app_data, "cli-helper").map(|(_, replaced)| replaced)
    }

    /// Only the change that `look` showed, and only if it still applies.
    pub fn change(&self, change: Change, shown: Uuid) -> Result<Setup, Refused> {
        let _busy = self.lock();
        let (setup, settings) = self.plan();
        if setup.shown != shown {
            return Err(Refused::Outdated);
        }
        let (possible, command) = match change {
            Change::Add => (setup.can_add, setup.with_helper),
            Change::Remove => (setup.can_remove, setup.without_helper),
        };
        if !possible {
            return Err(Refused::NotPossible);
        }
        let text = settings.text.as_deref().unwrap_or("{}\n");
        let edited = edit(text, command.as_deref()).ok_or(Refused::NotPossible)?;
        if change == Change::Add
            && let (Some(source), Some(app_data)) = (&self.copy_from, self.data.parent())
        {
            keep_in(source, app_data, "cli-helper").map_err(|_| Refused::Failed)?;
        }
        self.save(&edited).map_err(|_| Refused::Failed)?;
        if change == Change::Remove {
            // Nothing adds limits any more. A check also clears leftovers.
            let _ = self.samples().clear();
            if self.copy_from.is_some()
                && let Some(helper) = &self.helper
            {
                // A running program can't be deleted on Windows, so never fail removal.
                let _ = fs::remove_file(helper);
            }
        }
        Ok(self.look())
    }

    fn file(&self) -> PathBuf {
        self.folder.join("settings.json")
    }

    fn save(&self, text: &str) -> io::Result<()> {
        let file = self.file();
        fs::create_dir_all(&self.folder)?;
        let permissions = fs::metadata(&file).ok().map(|file| file.permissions());
        write(&file, text.as_bytes(), permissions)
    }

    fn plan(&self) -> (Setup, Settings) {
        let file = self.file();
        let settings = Settings::read(&file);
        let managed = self.managed();
        let current = settings.command.clone();
        let ours = current.as_deref().and_then(ours);
        let on_disk = self.helper.as_ref().is_some_and(|file| file.is_file());
        let available = on_disk || self.copy_from.as_ref().is_some_and(|file| file.is_file());
        let helper = self
            .helper
            .as_ref()
            .filter(|_| available && self.data.is_absolute());
        let words = helper.and_then(|helper| Some([helper.to_str()?, self.data.to_str()?]));
        let words = words.map(|words| words.map(|word| self.portable(word)));

        let mentioned = |text: &Option<String>| text.as_ref().is_some_and(|t| t.contains(HELPER));
        let by_hand = managed.iter().find(|(_, s)| mentioned(&s.command));
        let installed = match &ours {
            _ if by_hand.is_some() => Installed::ByHand,
            Some(ours) if on_disk && words.as_ref() == Some(&ours.words) => Installed::Yes,
            Some(_) => Installed::Elsewhere,
            None if mentioned(&settings.command) => Installed::ByHand,
            // Broken JSON may still hold it.
            None if settings.problem.is_some() && mentioned(&settings.text) => Installed::ByHand,
            None => Installed::No,
        };
        let original = match &ours {
            Some(ours) => ours.original.clone(),
            None => current.clone(),
        };
        let with_helper = words
            .as_ref()
            .filter(|_| matches!(installed, Installed::No | Installed::Elsewhere))
            .map(|words| self.command(words, original.as_deref()));
        let shell = match (&with_helper, &original) {
            _ if !self.windows => None,
            (Some(_), Some(_)) => Some(Manual::WindowsShell),
            (Some(command), None) if command.contains('\'') => Some(Manual::WindowsShell),
            _ => None,
        };
        let taken = managed
            .iter()
            .any(|(_, s)| s.has_status_line || s.managed_hooks_only);
        let disabled = settings.disabled || managed.iter().any(|(_, s)| s.disabled);
        let file_problem = settings.problem;
        let problem = file_problem
            .or(taken.then_some(Manual::Managed))
            .or(disabled.then_some(Manual::Disabled))
            .or(words.is_none().then_some(Manual::HelperMissing))
            .or(shell);
        let shown = match &settings.text {
            Some(text) => local_id(
                ProviderId::ClaudeCode,
                &["settings", &file.to_string_lossy(), text],
            ),
            None => local_id(
                ProviderId::ClaudeCode,
                &["no settings", &file.to_string_lossy()],
            ),
        };
        let removable = matches!(installed, Installed::Yes | Installed::Elsewhere);
        let setup = Setup {
            file: by_hand
                .map_or(&file, |(file, _)| file)
                .to_string_lossy()
                .into(),
            installed,
            can_add: with_helper.is_some() && problem.is_none(),
            can_remove: removable && file_problem.is_none(),
            without_helper: original.filter(|_| removable),
            with_helper,
            current,
            problem,
            shown,
        };
        (setup, settings)
    }

    /// Settings of an administrator win over the user's. Files that cannot be
    /// read here are left to Claude Code.
    fn managed(&self) -> Vec<(PathBuf, Settings)> {
        let mut files = vec![self.managed.join("managed-settings.json")];
        let more = fs::read_dir(self.managed.join("managed-settings.d"));
        files.extend(
            more.into_iter()
                .flatten()
                .flatten()
                .map(|file| file.path())
                .filter(|file| file.extension().is_some_and(|e| e == "json")),
        );
        files
            .into_iter()
            .map(|file| {
                let settings = Settings::read(&file);
                (file, settings)
            })
            .collect()
    }

    /// Git Bash and PowerShell both accept forward slashes.
    fn portable(&self, path: &str) -> String {
        if self.windows {
            path.replace('\\', "/")
        } else {
            path.into()
        }
    }

    fn command(&self, words: &[String; 2], original: Option<&str>) -> String {
        let quote = |word: &String| {
            let plain = |c: char| c.is_alphanumeric() || "_./:-".contains(c);
            if self.windows && word.chars().all(plain) {
                return word.clone();
            }
            format!("'{}'", word.replace('\'', r"'\''"))
        };
        let helper = format!("{} {}", quote(&words[0]), quote(&words[1]));
        match original {
            Some(original) => format!("{START}{helper}{MIDDLE}{original}{END}"),
            None => helper,
        }
    }
}

/// Copies `helper` into `app_data/<subdir>/milkmysub-status-line` if missing
/// or changed, preserving permissions. Also reports whether the copy changed.
fn keep_in(helper: &Path, app_data: &Path, subdir: &str) -> io::Result<(PathBuf, bool)> {
    if !app_data.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let folder = app_data.join(subdir);
    let kept = folder.join(helper_file_name());
    let content = fs::read(helper)?;
    if fs::read(&kept).is_ok_and(|old| old == content) {
        return Ok((kept, false));
    }
    fs::create_dir_all(&folder)?;
    write(&kept, &content, Some(fs::metadata(helper)?.permissions()))?;
    Ok((kept, true))
}

/// Copies the helper if this release has another one. After a failure an older
/// copy still works, and without one the app reports a missing helper.
fn keep(helper: &Path, app_data: &Path) -> PathBuf {
    let _ = keep_in(helper, app_data, "helper");
    app_data.join("helper").join(helper_file_name())
}

struct Ours {
    /// The helper and its folder.
    words: [String; 2],
    original: Option<String>,
}

/// Recognizes what `StatusLine::command` wrote, also after the user changed
/// their own part of it.
fn ours(command: &str) -> Option<Ours> {
    let (rest, wrapped) = match command.strip_prefix(START) {
        Some(rest) => (rest, true),
        None => (command.trim(), false),
    };
    let (helper, rest) = word(rest)?;
    let (folder, rest) = word(rest.strip_prefix(' ')?)?;
    let name = helper.rsplit(['/', '\\']).next()?;
    if name.strip_suffix(".exe").unwrap_or(name) != HELPER {
        return None;
    }
    let original = if wrapped {
        let original = rest.strip_prefix(MIDDLE)?.trim_end();
        Some(original.strip_suffix(END)?.to_owned())
    } else {
        rest.is_empty().then_some(None)?
    };
    Some(Ours {
        words: [helper, folder],
        original,
    })
}

/// The first word, quoted the way `StatusLine::command` does it.
fn word(text: &str) -> Option<(String, &str)> {
    let Some(mut rest) = text.strip_prefix('\'') else {
        let end = text.find([' ', ';']).unwrap_or(text.len());
        let (word, rest) = text.split_at(end);
        let plain = !word.is_empty() && !word.contains(['\'', '"', '$', '`', '\\', '|', '&']);
        return plain.then(|| (word.into(), rest));
    };
    let mut word = String::new();
    loop {
        let (part, after) = rest.split_once('\'')?;
        word.push_str(part);
        match after.strip_prefix(r"\''") {
            Some(more) => {
                word.push('\'');
                rest = more;
            }
            None => return Some((word, after)),
        }
    }
}

#[derive(Default)]
struct Settings {
    text: Option<String>,
    problem: Option<Manual>,
    has_status_line: bool,
    command: Option<String>,
    disabled: bool,
    managed_hooks_only: bool,
}

impl Settings {
    /// A missing file has no settings and no problem.
    fn read(file: &Path) -> Self {
        let mut settings = Self::default();
        if !file.is_absolute() {
            // Which folder it is depends on where Claude Code starts.
            settings.problem = Some(Manual::Unreadable);
            return settings;
        }
        let found = match fs::symlink_metadata(file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return settings,
            found => found,
        };
        settings.text = fs::read_to_string(file).ok();
        let parsed = settings.text.as_deref().and_then(members);
        let Some(all) = parsed else {
            settings.problem = Some(Manual::Unreadable);
            return settings;
        };
        let value = |name| member(&all, name).and_then(|m| from_str::<Value>(m.value.get()).ok());
        settings.disabled = value("disableAllHooks") == Some(Value::Bool(true));
        settings.managed_hooks_only = value("allowManagedHooksOnly") == Some(Value::Bool(true));
        let status_line = value("statusLine");
        settings.has_status_line = status_line.is_some();
        settings.command = status_line.as_ref().and_then(|line| {
            let command = line["command"].as_str()?;
            let usable = line["type"] == "command" && !command.trim().is_empty();
            usable.then(|| command.into())
        });
        settings.problem = match found {
            Ok(found) if found.is_symlink() => Some(Manual::Linked),
            Ok(found) if found.permissions().readonly() => Some(Manual::ReadOnly),
            _ if settings.has_status_line && settings.command.is_none() => {
                Some(Manual::NotACommand)
            }
            _ => None,
        };
        settings
    }
}

struct Member<'a> {
    name: String,
    key: &'a RawValue,
    value: &'a RawValue,
}

/// The members of a JSON object in order, still as text.
fn members(text: &str) -> Option<Vec<Member<'_>>> {
    struct Members<'a>(Vec<Member<'a>>);
    impl<'de: 'a, 'a> Deserialize<'de> for Members<'a> {
        fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
            struct Collect;
            impl<'de> Visitor<'de> for Collect {
                type Value = Vec<Member<'de>>;
                fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str("an object")
                }
                fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                    let mut all: Vec<Member<'de>> = vec![];
                    while let Some((key, value)) = map.next_entry::<&RawValue, &RawValue>()? {
                        let name = from_str(key.get()).map_err(serde::de::Error::custom)?;
                        // Which one counts would be a guess.
                        if all.iter().any(|member| member.name == name) {
                            return Err(serde::de::Error::custom("duplicate"));
                        }
                        all.push(Member { name, key, value });
                    }
                    Ok(all)
                }
            }
            from.deserialize_map(Collect).map(Members)
        }
    }
    Some(from_str::<Members>(text).ok()?.0)
}

fn member<'a, 'b>(all: &'b [Member<'a>], name: &str) -> Option<&'b Member<'a>> {
    all.iter().find(|member| member.name == name)
}

/// The settings with another status line command, or without a status line.
fn edit(text: &str, command: Option<&str>) -> Option<String> {
    let start = |part: &RawValue| part.get().as_ptr() as usize - text.as_ptr() as usize;
    let end = |part: &RawValue| start(part) + part.get().len();
    let all = members(text)?;
    let position = all.iter().position(|member| member.name == "statusLine");
    let (range, new) = match (position, command) {
        (Some(at), Some(command)) => {
            let line = members(all[at].value.get())?;
            let old = member(&line, "command")?.value;
            (start(old)..end(old), Value::from(command).to_string())
        }
        (Some(at), None) if at > 0 => (end(all[at - 1].value)..end(all[at].value), String::new()),
        (Some(_), None) => match all.get(1) {
            Some(next) => (start(all[0].key)..start(next.key), String::new()),
            None => (text.find('{')? + 1..text.rfind('}')?, String::new()),
        },
        (None, Some(command)) => {
            let line = format!(
                r#""statusLine": {{"type": "command", "command": {}}}"#,
                Value::from(command)
            );
            match all.last() {
                Some(last) => {
                    let before = &text[..start(last.key)];
                    let space = &before[before.trim_end().len()..];
                    let at = end(last.value);
                    (at..at, format!(",{space}{line}"))
                }
                None => (
                    text.find('{')? + 1..text.rfind('}')?,
                    format!("\n  {line}\n"),
                ),
            }
        }
        (None, None) => return None,
    };
    let edited = format!("{}{new}{}", &text[..range.start], &text[range.end..]);
    members(&edited).is_some().then_some(edited)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        dir: tempfile::TempDir,
        line: StatusLine,
    }

    const OLD: &str = r#"jq -r '.model.display_name' # "model""#;

    impl Fake {
        fn new(settings: Option<&str>) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let base = dir.path().join("Zoë's & 王");
            fs::create_dir_all(base.join("app")).unwrap();
            let helper = base.join("app").join(HELPER);
            fs::write(&helper, "").unwrap();
            let mut line = StatusLine::new(
                &base.join(".claude"),
                &base.join("managed"),
                Some(&helper),
                &base.join("data"),
            );
            line.windows = false;
            let fake = Self { dir, line };
            if let Some(settings) = settings {
                fs::create_dir(&fake.line.folder).unwrap();
                fs::write(fake.line.file(), settings).unwrap();
            }
            fake
        }

        fn text(&self) -> String {
            fs::read_to_string(self.line.file()).unwrap()
        }

        fn change(&self, change: Change) -> Result<Setup, Refused> {
            self.line.change(change, self.line.look().shown)
        }
    }

    #[test]
    fn a_kept_helper_has_one_path_and_follows_an_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let mut paths = Vec::new();
        for (mount, content) in [(".mount_a", "old"), (".mount_b", "new")] {
            let helper = dir.path().join(mount).join(HELPER);
            fs::create_dir(helper.parent().unwrap()).unwrap();
            fs::write(&helper, content).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let kept = keep(&helper, &data);
            assert_eq!(fs::read_to_string(&kept).unwrap(), content);
            assert_eq!(
                fs::metadata(&kept).unwrap().permissions(),
                fs::metadata(&helper).unwrap().permissions()
            );
            paths.push(kept);
        }
        assert_eq!(paths[0], paths[1]);
        // The old copy still works if the next one cannot be read.
        assert_eq!(keep(&dir.path().join("missing"), &data), paths[0]);
        assert_eq!(fs::read_to_string(&paths[0]).unwrap(), "new");
    }

    #[test]
    fn adding_and_removing_gives_back_the_same_file() {
        for (settings, current) in [
            (
                "{\n  \"model\": \"x\",\n  \"env\": {\"A\": \"1\"}\n}\n",
                None,
            ),
            ("{\"model\":\"x\"}", None),
            ("{\r\n\t\"model\": 1.50\r\n}\r\n", None),
            (
                "{\"statusLine\": {\"type\": \"command\", \"command\": \"echo hi\", \"padding\": 0}, \"z\": [1,  2]}",
                Some("echo hi"),
            ),
            (
                "{\"a\":1, \"statusLine\" : {\"command\":\"~/x.sh\\n# end\",\"type\":\"command\"}}",
                Some("~/x.sh\n# end"),
            ),
            ("{}\n", None),
        ] {
            let fake = Fake::new(Some(settings));
            let before = fake.line.look();
            assert_eq!(before.current.as_deref(), current);
            assert_eq!(before.installed, Installed::No);
            assert_eq!(fake.text(), settings, "looking changes nothing");
            let added = fake.change(Change::Add).unwrap();
            assert_eq!(added.installed, Installed::Yes);
            assert_eq!(added.current, before.with_helper);
            assert_eq!(added.without_helper.as_deref(), current);
            assert!(added.can_remove && !added.can_add);
            let value: Value = from_str(&fake.text()).unwrap();
            assert_eq!(value["statusLine"]["type"], "command");
            let removed = fake.change(Change::Remove).unwrap();
            assert_eq!(removed, before);
            assert_eq!(fake.text(), settings);
        }
    }

    #[test]
    fn without_a_known_folder_nothing_is_touched() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join(HELPER);
        fs::write(&helper, "").unwrap();
        let (none, some) = (Path::new(""), dir.path());
        for (folder, data) in [(none, some), (some, none)] {
            let line = StatusLine::new(folder, &dir.path().join("managed"), Some(&helper), data);
            let setup = line.look();
            assert!(setup.problem.is_some() && !setup.can_add && !setup.can_remove);
            let refused = line.change(Change::Add, setup.shown);
            assert_eq!(refused, Err(Refused::NotPossible));
            assert_eq!(line.samples().clear().is_err(), data == none);
        }
    }

    /// `src/Claude.test.tsx` shows this. To update the file after a change on
    /// purpose, run this test with `MMS_UPDATE_FIXTURES=1`.
    #[test]
    fn the_window_gets_the_recorded_setup() {
        let recorded = serde_json::json!({
            "setup": Setup {
                file: "/home/user/.claude/settings.json".into(),
                installed: Installed::No,
                current: Some("my-line".into()),
                with_helper: Some("helper; my-line".into()),
                without_helper: None,
                can_add: true,
                can_remove: false,
                problem: None,
                shown: Uuid::from_u128(1),
            },
            "installed": [Installed::No, Installed::Yes, Installed::Elsewhere, Installed::ByHand],
            "problems": [
                Manual::Managed, Manual::Disabled, Manual::HelperMissing, Manual::Linked,
                Manual::ReadOnly, Manual::Unreadable, Manual::NotACommand, Manual::WindowsShell,
            ],
            "refused": [Refused::Outdated, Refused::NotPossible, Refused::Failed],
        });
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/claude-status-line-v1.json"
        );
        if env::var_os("MMS_UPDATE_FIXTURES").is_some() {
            let text = serde_json::to_string_pretty(&recorded).unwrap() + "\n";
            fs::write(path, text).unwrap();
        }
        let expected: Value = from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(recorded, expected);
    }

    #[test]
    fn a_missing_file_is_created() {
        let fake = Fake::new(None);
        assert_eq!(fake.line.look().installed, Installed::No);
        assert!(!fake.line.folder.exists());
        assert_eq!(fake.change(Change::Add).unwrap().installed, Installed::Yes);
        fake.change(Change::Remove).unwrap();
        assert_eq!(fake.text(), "{}\n");
    }

    #[test]
    fn removal_keeps_what_the_user_changed_since() {
        let old = Value::from(OLD);
        let settings =
            format!("{{\n  \"statusLine\": {{\"type\": \"command\", \"command\": {old}}}\n}}\n");
        let fake = Fake::new(Some(&settings));
        fake.change(Change::Add).unwrap();
        // New settings around it, and a change inside their own command.
        let edited = fake
            .text()
            .replace("display_name", "id")
            .replacen("{", "{\n  \"model\": \"later\",", 1)
            .replace("\"type\"", "\"padding\": 2, \"type\"");
        fs::write(fake.line.file(), edited).unwrap();
        assert_eq!(fake.line.look().installed, Installed::Yes);
        fake.change(Change::Remove).unwrap();
        let expected = settings
            .replace("display_name", "id")
            .replacen("{", "{\n  \"model\": \"later\",", 1)
            .replace("\"type\"", "\"padding\": 2, \"type\"");
        assert_eq!(fake.text(), expected);

        // Another status line since then: there is nothing to remove.
        fake.change(Change::Add).unwrap();
        fs::write(fake.line.file(), &settings).unwrap();
        assert_eq!(fake.change(Change::Remove), Err(Refused::NotPossible));
        assert_eq!(fake.text(), settings);

        // The helper inside a command of the user's own.
        let helper = fake.line.helper.as_ref().unwrap().to_str().unwrap();
        let own = Value::from(format!("tee >('{helper}' /x) | other"));
        let own = format!("{{\"statusLine\": {{\"type\": \"command\", \"command\": {own}}}}}");
        fs::write(fake.line.file(), &own).unwrap();
        let setup = fake.line.look();
        assert_eq!(setup.installed, Installed::ByHand);
        assert!(!setup.can_add && !setup.can_remove && setup.with_helper.is_none());
        assert_eq!(fake.change(Change::Remove), Err(Refused::NotPossible));
        assert_eq!(fake.text(), own);
    }

    #[test]
    fn a_change_needs_the_preview_of_the_present_file() {
        let fake = Fake::new(Some("{\"a\": 1}"));
        let shown = fake.line.look().shown;
        fs::write(fake.line.file(), "{\"a\": 2}").unwrap();
        assert_eq!(fake.line.change(Change::Add, shown), Err(Refused::Outdated));
        fs::remove_file(fake.line.file()).unwrap();
        assert_eq!(fake.line.change(Change::Add, shown), Err(Refused::Outdated));
        assert!(!fake.line.file().exists());
    }

    #[test]
    fn a_moved_helper_can_be_updated_or_removed() {
        let settings = format!(
            "{{\"statusLine\": {{\"type\": \"command\", \"command\": {}}}}}",
            Value::from(OLD)
        );
        for change in [Change::Add, Change::Remove] {
            let mut fake = Fake::new(Some(&settings));
            fake.change(Change::Add).unwrap();
            let moved = fake.dir.path().join(HELPER);
            fs::write(&moved, "").unwrap();
            fake.line.helper = Some(moved.clone());
            let setup = fake.line.look();
            assert_eq!(setup.installed, Installed::Elsewhere);
            assert!(setup.can_add && setup.can_remove);
            let after = fake.change(change).unwrap();
            if change == Change::Add {
                assert_eq!(after.installed, Installed::Yes);
                let command = after.current.unwrap();
                assert!(command.contains(moved.to_str().unwrap()));
                assert_eq!(command.matches(HELPER).count(), 1);
                assert_eq!(after.without_helper.as_deref(), Some(OLD));
            } else {
                assert_eq!(fake.text(), settings);
            }
        }
    }

    #[test]
    fn settings_it_cannot_own_are_left_alone() {
        for (settings, problem) in [
            ("{\"a\": 1,}", Manual::Unreadable),
            ("// note\n{}", Manual::Unreadable),
            ("[]", Manual::Unreadable),
            ("", Manual::Unreadable),
            (
                "{\"statusLine\": {}, \"statusLine\": {}}",
                Manual::Unreadable,
            ),
            ("{\"disableAllHooks\": true}", Manual::Disabled),
            ("{\"statusLine\": null}", Manual::NotACommand),
            (
                "{\"statusLine\": {\"type\": \"other\", \"command\": \"x\"}}",
                Manual::NotACommand,
            ),
        ] {
            let fake = Fake::new(Some(settings));
            let setup = fake.line.look();
            assert_eq!(setup.problem, Some(problem), "{settings}");
            assert!(setup.with_helper.is_some(), "for doing it by hand");
            assert_eq!(fake.change(Change::Add), Err(Refused::NotPossible));
            assert_eq!(fake.text(), settings);
        }

        let fake = Fake::new(Some("{}"));
        let mut permissions = fs::metadata(fake.line.file()).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(fake.line.file(), permissions.clone()).unwrap();
        assert_eq!(fake.line.look().problem, Some(Manual::ReadOnly));
        assert_eq!(fake.change(Change::Add), Err(Refused::NotPossible));
        #[cfg(windows)]
        {
            // Windows cannot delete the test folder otherwise.
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(fake.line.file(), permissions).unwrap();
        }

        let mut fake = Fake::new(Some("{}"));
        // A package without the helper has a path to a file that isn't there.
        let absent = fake.dir.path().join("elsewhere").join(HELPER);
        for helper in [None, Some(absent)] {
            fake.line.helper = helper;
            let setup = fake.line.look();
            assert_eq!(setup.problem, Some(Manual::HelperMissing));
            assert_eq!((setup.can_add, setup.with_helper), (false, None));
            assert_eq!(fake.change(Change::Add), Err(Refused::NotPossible));
            assert_eq!(fs::read_to_string(fake.line.file()).unwrap(), "{}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_file_stays_a_link_and_permissions_stay() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let fake = Fake::new(Some("{\"a\": 1}"));
        let mode = |mode| fs::Permissions::from_mode(mode);
        fs::set_permissions(fake.line.file(), mode(0o640)).unwrap();
        fake.change(Change::Add).unwrap();
        let now = fs::metadata(fake.line.file()).unwrap().permissions();
        assert_eq!(now.mode() & 0o777, 0o640);

        let real = fake.dir.path().join("dotfiles.json");
        fs::write(&real, "{}").unwrap();
        fs::remove_file(fake.line.file()).unwrap();
        symlink(&real, fake.line.file()).unwrap();
        assert_eq!(fake.line.look().problem, Some(Manual::Linked));
        assert_eq!(fake.change(Change::Add), Err(Refused::NotPossible));
        assert_eq!(fs::read_to_string(&real).unwrap(), "{}");
    }

    #[test]
    fn managed_settings_stop_setup_and_never_removal() {
        for (file, managed, problem) in [
            (
                "managed-settings.json",
                "{\"statusLine\": {}}",
                Manual::Managed,
            ),
            (
                "managed-settings.json",
                "{\"allowManagedHooksOnly\": true}",
                Manual::Managed,
            ),
            (
                "managed-settings.d/10.json",
                "{\"disableAllHooks\": true}",
                Manual::Disabled,
            ),
        ] {
            let fake = Fake::new(Some("{\"a\": 1}"));
            fake.change(Change::Add).unwrap();
            let file = fake.line.managed.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, managed).unwrap();
            let setup = fake.line.look();
            assert_eq!(setup.problem, Some(problem));
            assert!(setup.can_remove);
            fake.change(Change::Remove).unwrap();
            assert_eq!(fake.text(), "{\"a\": 1}");
            assert_eq!(fake.change(Change::Add), Err(Refused::NotPossible));
        }
        // An administrator can add the helper too.
        let fake = Fake::new(None);
        fs::create_dir_all(&fake.line.managed).unwrap();
        let file = fake.line.managed.join("managed-settings.json");
        let command = Value::from(fake.line.look().with_helper.unwrap());
        let text = format!("{{\"statusLine\": {{\"type\": \"command\", \"command\": {command}}}}}");
        fs::write(&file, text).unwrap();
        let setup = fake.line.look();
        assert_eq!(setup.installed, Installed::ByHand);
        assert_eq!(setup.file, file.to_string_lossy());
        assert!(fake.line.runs());
    }

    #[test]
    fn on_windows_only_a_command_for_every_shell_is_written() {
        let mut fake = Fake::new(Some("{}"));
        fake.line.windows = true;
        // A space or quote in the path needs a different form in PowerShell.
        assert_eq!(fake.line.look().problem, Some(Manual::WindowsShell));
        let words = [
            r"C:\Users\王\App\milkmysub-status-line.exe",
            r"C:\d-1\status-line",
        ];
        let words = words.map(|word| fake.line.portable(word));
        let command = fake.line.command(&words, None);
        assert_eq!(
            command,
            "C:/Users/王/App/milkmysub-status-line.exe C:/d-1/status-line"
        );
        assert_eq!(ours(&command).unwrap().words, words);
        let wrapped = fake.line.command(&words, Some(OLD));
        let ours = ours(&wrapped).unwrap();
        assert_eq!((ours.words, ours.original.as_deref()), (words, Some(OLD)));
    }
}
