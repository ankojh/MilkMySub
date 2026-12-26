//! The two limits that a Claude Code status line passes on.
//!
//! Claude Code gives its status line a session's folders, transcript, costs
//! and more. The helper keeps the percentage and reset time of the five-hour
//! and weekly limits. Everything else ends with the helper's process.
//!
//! None of it names the account. The app writes down which sign-in it saw and
//! when. The helper adds limits only for a Claude Code process that started
//! after that, because an older one may still use the previous account.
use crate::{status_line::config_folder, values::local_id};
use mms_domain::{Percentage, ProviderId};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    env, fs,
    io::{self, Read, Write},
    panic,
    path::{Path, PathBuf},
    process::exit,
    thread,
    time::Duration,
};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System};
use tempfile::NamedTempFile;
use time::OffsetDateTime;
use uuid::Uuid;

const DAY: i64 = 24 * 60 * 60;
pub(crate) const FIVE_HOURS: u32 = 5 * 60 * 60;
pub(crate) const WEEK: u32 = 7 * 24 * 60 * 60;
/// Claude Code waits for the status line, so the helper gives up early.
const PATIENCE: Duration = Duration::from_millis(500);
/// Start times are whole seconds, counted from an estimated boot time.
const SLACK: i64 = 1;
const MAX_INPUT: u64 = 1024 * 1024;
/// With one of these a session may not use the subscription's sign-in.
const OTHER_CREDENTIALS: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_VERTEX",
];

/// The sign-in that new limits belong to.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Link {
    /// Changes with every new sign-in. Holds nothing that names the account.
    pub sign_in: Uuid,
    /// The Claude Code configuration folder, as an ID.
    pub folder: Uuid,
    /// When the app saw this sign-in, in Unix seconds.
    pub since: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Sample {
    pub used: f64,
    pub resets_at: i64,
    /// When Claude Code first passed this value on.
    pub observed_at: i64,
}

impl Sample {
    /// Values that Claude Code could have sent at `observed_at`.
    pub fn valid(&self, seconds: u32) -> bool {
        let left = self.resets_at.saturating_sub(self.observed_at);
        Percentage::try_from(self.used).is_ok()
            && self.observed_at >= 0
            // More than the period means another unit, such as milliseconds.
            && (1..=i64::from(seconds) + DAY).contains(&left)
    }

    fn read(window: &Value, seconds: u32, now: i64) -> Option<Self> {
        let sample = Self {
            used: window["used_percentage"].as_f64()?,
            resets_at: window["resets_at"].as_i64()?,
            observed_at: now,
        };
        sample.valid(seconds).then_some(sample)
    }

    /// Usage only grows until the reset. An idle session repeats its last
    /// values, so a lower one is an older one.
    fn follows(&self, old: &Self) -> bool {
        (self.resets_at, self.used) > (old.resets_at, old.used)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub(crate) struct Limits {
    link: Link,
    pub five_hour: Option<Sample>,
    pub seven_day: Option<Sample>,
}

/// The only parts of the input that are ever looked at.
#[derive(Deserialize)]
struct Input {
    rate_limits: RateLimits,
}

#[derive(Deserialize)]
struct RateLimits {
    #[serde(default)]
    five_hour: Value,
    #[serde(default)]
    seven_day: Value,
}

/// A folder with one file from the app and one from the helper.
pub(crate) struct Samples {
    folder: PathBuf,
}

impl Samples {
    pub fn new(folder: &Path) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    fn link_file(&self) -> PathBuf {
        self.folder.join("sign-in.json")
    }

    fn limits_file(&self) -> PathBuf {
        self.folder.join("limits.json")
    }

    pub fn link(&self) -> Option<Link> {
        read(&self.link_file())
    }

    /// Limits that were added for this very sign-in.
    pub fn limits(&self, link: Link) -> Option<Limits> {
        read(&self.limits_file()).filter(|limits: &Limits| limits.link == link)
    }

    /// Drop what is there and accept limits for another sign-in.
    pub fn begin(&self, link: Link) -> io::Result<()> {
        self.clear()?;
        let mut folder = fs::DirBuilder::new();
        folder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
        folder.create(&self.folder)?;
        write(&self.link_file(), &serde_json::to_vec(&link)?, None)
    }

    /// Without the sign-in file the helper adds nothing.
    pub fn clear(&self) -> io::Result<()> {
        // The computer names no folder for the app's data.
        if !self.folder.is_absolute() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        for file in [self.link_file(), self.limits_file()] {
            match fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                _ => {}
            }
        }
        Ok(())
    }

    /// Keep the limits in `input` that are newer than the known ones.
    fn add(
        &self,
        input: impl Read,
        folder: Uuid,
        now: i64,
        claude_started: impl FnOnce() -> Option<i64>,
    ) -> Option<()> {
        let link = self.link().filter(|link| link.folder == folder)?;
        let mut text = vec![];
        input.take(MAX_INPUT).read_to_end(&mut text).ok()?;
        let Input { rate_limits } = serde_json::from_slice(&text).ok()?;
        let old = self.limits(link);
        let windows = [
            (
                Sample::read(&rate_limits.five_hour, FIVE_HOURS, now),
                old.and_then(|old| old.five_hour),
            ),
            (
                Sample::read(&rate_limits.seven_day, WEEK, now),
                old.and_then(|old| old.seven_day),
            ),
        ];
        let news = |(new, old): &(Option<Sample>, Option<Sample>)| {
            new.is_some_and(|new| old.is_none_or(|old| new.follows(&old)))
        };
        if !windows.iter().any(news) || claude_started()? <= link.since + SLACK {
            return None;
        }
        // Both came with one answer, so an equal value is confirmed too. A
        // limit that is missing keeps its last value and that value's time.
        let [five_hour, seven_day] = windows.map(|(new, old)| match (new, old) {
            (Some(new), Some(old)) if old.follows(&new) => Some(old),
            (new, old) => new.or(old),
        });
        let limits = Limits {
            link,
            five_hour,
            seven_day,
        };
        write(
            &self.limits_file(),
            &serde_json::to_vec(&limits).ok()?,
            None,
        )
        .ok()
    }
}

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Replace a file at once, so that nobody reads half of it. Without explicit
/// permissions only the user can read it.
pub(crate) fn write(
    file: &Path,
    content: &[u8],
    permissions: Option<fs::Permissions>,
) -> io::Result<()> {
    let folder = file.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut new = NamedTempFile::new_in(folder)?;
    new.write_all(content)?;
    if let Some(permissions) = permissions {
        new.as_file().set_permissions(permissions)?;
    }
    new.as_file().sync_all()?;
    new.persist(file)?;
    Ok(())
}

pub(crate) fn folder_id(folder: &Path) -> Uuid {
    let real = dunce::canonicalize(folder).unwrap_or_else(|_| folder.into());
    local_id(ProviderId::ClaudeCode, &["folder", &real.to_string_lossy()])
}

/// The status line helper: reads a session from stdin and keeps its limits in
/// the folder given as the only argument. It prints nothing and always
/// succeeds, so it can never disturb the user's own status line.
pub fn pass_limits() -> ! {
    panic::set_hook(Box::new(|_| {}));
    thread::spawn(|| {
        thread::sleep(PATIENCE);
        exit(0);
    });
    let _ = panic::catch_unwind(|| {
        let set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
        if OTHER_CREDENTIALS.into_iter().any(set) {
            return None;
        }
        let samples = Samples::new(Path::new(&env::args_os().nth(1)?));
        let folder = folder_id(&config_folder()?);
        let now = OffsetDateTime::now_utc().unix_timestamp();
        samples.add(io::stdin().lock(), folder, now, claude_started)
    });
    exit(0)
}

/// When the program that runs this status line started, in Unix seconds. A
/// session's own clock does not tell, because clearing a session restarts it.
fn claude_started() -> Option<i64> {
    const SHELLS: [&str; 11] = [
        "ash",
        "bash",
        "busybox",
        "cmd",
        "dash",
        "fish",
        "ksh",
        "powershell",
        "pwsh",
        "sh",
        "zsh",
    ];
    let mut system = System::new().ok()?;
    let mut pid = sysinfo::get_current_pid().ok()?;
    let mut child: Option<u64> = None;
    for _ in 0..8 {
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&[pid]),
            false,
            ProcessRefreshKind::nothing(),
        );
        let process = system.process(pid)?;
        let started = process.start_time();
        let name = process.name().to_string_lossy().to_lowercase();
        let shell = SHELLS.contains(&name.strip_suffix(".exe").unwrap_or(&name));
        match child {
            // The parent has ended and its number belongs to another one.
            Some(child) if started > child => return None,
            // Limits come with an answer, so Claude Code has run for a while.
            // This is a script that was started just now to run the helper.
            Some(child) if !shell && child - started < 2 => return None,
            Some(_) if !shell => return i64::try_from(started).ok(),
            _ => child = Some(started),
        }
        pid = process.parent()?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_798_279_200; // 2026-12-26T10:00:00Z
    const RESET: i64 = NOW + 7200;

    struct Kept {
        dir: tempfile::TempDir,
        samples: Samples,
        link: Link,
    }

    fn link(sign_in: u128, since: i64) -> Link {
        Link {
            sign_in: Uuid::from_u128(sign_in),
            folder: Uuid::from_u128(7),
            since,
        }
    }

    impl Kept {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let samples = Samples::new(&dir.path().join("status-line"));
            let link = link(1, NOW - 100);
            samples.begin(link).unwrap();
            Self { dir, samples, link }
        }

        fn add(&self, input: &Value, now: i64) -> Option<()> {
            let text = input.to_string();
            let started = || Some(self.link.since + 2);
            self.samples
                .add(text.as_bytes(), self.link.folder, now, started)
        }

        /// Percentage, reset and observation of both limits.
        fn kept(&self) -> [Option<(f64, i64, i64)>; 2] {
            let limits = self.samples.limits(self.link);
            let limits = limits.map_or([None; 2], |l| [l.five_hour, l.seven_day]);
            limits.map(|l| l.map(|l| (l.used, l.resets_at, l.observed_at)))
        }
    }

    fn window(used: f64, resets_at: i64) -> Value {
        json!({ "used_percentage": used, "resets_at": resets_at })
    }

    fn both(short: f64, weekly: f64) -> Value {
        json!({ "rate_limits": {
            "five_hour": window(short, RESET), "seven_day": window(weekly, NOW + 3 * DAY),
        }})
    }

    #[test]
    fn a_missing_limit_keeps_its_last_value_and_time() {
        let kept = Kept::new();
        assert_eq!(kept.add(&json!({}), NOW), None);
        assert_eq!(kept.add(&json!({ "rate_limits": {} }), NOW), None);
        assert_eq!(kept.kept(), [None, None]);
        kept.add(&both(23.5, 41.2), NOW).unwrap();
        let weekly = json!({ "rate_limits": { "seven_day": window(42.0, NOW + 3 * DAY) } });
        kept.add(&weekly, NOW + 60).unwrap();
        assert_eq!(kept.add(&json!({}), NOW + 90), None);
        assert_eq!(
            kept.kept(),
            [
                Some((23.5, RESET, NOW)),
                Some((42.0, NOW + 3 * DAY, NOW + 60))
            ]
        );
    }

    #[test]
    fn repeated_values_do_not_look_new() {
        let kept = Kept::new();
        kept.add(&both(30.0, 41.0), NOW).unwrap();
        for old in [both(30.0, 41.0), both(20.0, 40.0)] {
            assert_eq!(kept.add(&old, NOW + 600), None);
        }
        assert_eq!(kept.kept()[0], Some((30.0, RESET, NOW)));
        // One value moved, so this is a new answer and confirms the other.
        kept.add(&both(31.0, 41.0), NOW + 900).unwrap();
        assert_eq!(kept.kept()[1], Some((41.0, NOW + 3 * DAY, NOW + 900)));
        // After the reset a lower value is right.
        let next = json!({ "rate_limits": { "five_hour": window(1.0, RESET + 18_000) } });
        kept.add(&next, RESET + 5).unwrap();
        assert_eq!(kept.kept()[0], Some((1.0, RESET + 18_000, RESET + 5)));
        assert_eq!(kept.add(&both(99.0, 41.0), RESET - 5), None);
    }

    #[test]
    fn values_that_cannot_be_right_are_left_out_one_by_one() {
        for odd in [
            window(-0.1, RESET),
            window(100.1, RESET),
            window(5.0, NOW),
            window(5.0, NOW - 1),
            window(5.0, RESET * 1000),
            json!({ "used_percentage": "5", "resets_at": RESET }),
            json!({ "used_percentage": 5, "resets_at": "2026-12-26T12:00:00Z" }),
            json!({ "used_percentage": 5 }),
            json!({ "resets_at": RESET }),
            json!(null),
            json!([5, RESET]),
        ] {
            let kept = Kept::new();
            let input = json!({ "rate_limits": {
                "five_hour": odd, "seven_day": window(0.0, NOW + DAY),
            }});
            kept.add(&input, NOW).unwrap();
            assert_eq!(kept.kept(), [None, Some((0.0, NOW + DAY, NOW))], "{odd}");
        }
        for odd in [
            "",
            "[]",
            "{\"rate_limits\":[]}",
            "{\"rate_limits\":",
            "\u{0}",
        ] {
            let kept = Kept::new();
            let id = kept.link.folder;
            let added = kept.samples.add(odd.as_bytes(), id, NOW, || Some(NOW));
            assert_eq!(added, None);
        }
    }

    #[test]
    fn only_a_session_of_the_current_sign_in_adds_limits() {
        let kept = Kept::new();
        let text = both(10.0, 20.0).to_string();
        let add = |folder, started| {
            kept.samples
                .add(text.as_bytes(), folder, NOW, move || started)
        };
        let (folder, since) = (kept.link.folder, kept.link.since);
        // Started before the app saw this sign-in, or at an unknown time.
        assert_eq!(add(folder, Some(since - 5)), None);
        assert_eq!(add(folder, Some(since + 1)), None);
        assert_eq!(add(folder, None), None);
        // Another configuration folder has another sign-in.
        assert_eq!(add(Uuid::from_u128(8), Some(since + 2)), None);
        assert_eq!(kept.kept(), [None, None]);
        add(folder, Some(since + 2)).unwrap();
        assert!(kept.kept()[0].is_some());

        // A new sign-in drops the limits, and a file that a helper finishes
        // writing after that still belongs to the old one.
        let late = fs::read(kept.samples.limits_file()).unwrap();
        let next = link(2, NOW);
        kept.samples.begin(next).unwrap();
        assert!(!kept.samples.limits_file().exists());
        assert_eq!(add(folder, Some(since + 2)), None);
        fs::write(kept.samples.limits_file(), late).unwrap();
        assert_eq!(kept.samples.limits(next), None);
        // The next sample replaces it instead of adding to it.
        add(folder, Some(NOW + 2)).unwrap();
        assert!(kept.samples.limits(next).is_some());

        kept.samples.clear().unwrap();
        assert_eq!(add(folder, Some(NOW + 2)), None);
        assert_eq!(
            fs::read_dir(kept.dir.path().join("status-line"))
                .unwrap()
                .count(),
            0
        );
    }

    #[test]
    fn nothing_but_the_two_limits_is_stored() {
        let kept = Kept::new();
        let mut input = both(23.5, 41.2);
        input["session_id"] = json!("private-session");
        input["transcript_path"] = json!("/home/private/transcript.jsonl");
        input["workspace"] = json!({ "current_dir": "/home/private/work" });
        input["cost"] = json!({ "total_cost_usd": 987.25 });
        input["rate_limits"]["spend_limit"] = json!({ "used_percentage": 77.125 });
        input["rate_limits"]["five_hour"]["note"] = json!("private-note");
        kept.add(&input, NOW).unwrap();
        let files = fs::read_dir(kept.dir.path().join("status-line")).unwrap();
        let mut names = vec![];
        for file in files {
            let file = file.unwrap();
            let text = fs::read_to_string(file.path()).unwrap();
            for private in ["private", "home", "987", "77", "transcript", "session"] {
                assert!(!text.contains(private), "{text}");
            }
            #[cfg(unix)]
            {
                let mode = std::os::unix::fs::MetadataExt::mode(&file.metadata().unwrap());
                assert_eq!(mode & 0o777, 0o600);
            }
            names.push(file.file_name());
        }
        names.sort();
        assert_eq!(names, ["limits.json", "sign-in.json"]);
        let limits: Value = read(&kept.samples.limits_file()).unwrap();
        let sample = |used: f64, resets_at: i64| json!({ "used": used, "resets_at": resets_at, "observed_at": NOW });
        let expected = json!({
            "link": { "sign_in": kept.link.sign_in, "folder": kept.link.folder, "since": kept.link.since },
            "five_hour": sample(23.5, RESET),
            "seven_day": sample(41.2, NOW + 3 * DAY),
        });
        assert_eq!(limits, expected);
    }
}
