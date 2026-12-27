//! Reads the one file that the user selected for a task, and makes the text
//! that a provider would get. It opens no other file and no folder.
//!
//! A file that seems to hold a credential is refused as a whole, because one
//! that was found can mean that another one was missed. A private path is
//! replaced. No rule finds everything, so the user always reads the result.
use mms_storage::{MAX_INPUT, TaskInput};
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

/// What stands for a private path.
pub const PRIVATE_PATH: &str = "[private path]";
const SECRET: &str =
    "This file seems to contain a password, key or token. Select a file without one.";

/// Text for the user. It never repeats the file.
type Refused = &'static str;

pub(crate) fn read(path: &Path, home: Option<&Path>) -> Result<TaskInput, Refused> {
    const UNREADABLE: Refused = "This file cannot be read. Select another file.";
    let name = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    };
    let file = name(path).ok_or(UNREADABLE)?;
    // A link can have a harmless name.
    let resolved = fs::canonicalize(path).map_err(|_| UNREADABLE)?;
    if [Some(&file), name(&resolved).as_ref()]
        .into_iter()
        .flatten()
        .any(|name| for_secrets(name))
    {
        return Err(SECRET);
    }
    // Opening a pipe or a device could wait forever.
    if !fs::metadata(&resolved).is_ok_and(|found| found.is_file()) {
        return Err(UNREADABLE);
    }
    let mut bytes = vec![];
    let most = MAX_INPUT as u64 + 1;
    let opened = File::open(&resolved).map_err(|_| UNREADABLE)?;
    opened
        .take(most)
        .read_to_end(&mut bytes)
        .map_err(|_| UNREADABLE)?;
    let body = clean(bytes, home)?;
    Ok(TaskInput { file, body })
}

/// The text as it would be sent.
fn clean(bytes: Vec<u8>, home: Option<&Path>) -> Result<String, Refused> {
    const TOO_LARGE: Refused = "This file is too large. Select a file of at most 64 KB.";
    if bytes.len() > MAX_INPUT {
        return Err(TOO_LARGE);
    }
    let text = String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains('\0'))
        .ok_or("This is not a text file. Select a UTF-8 text file.")?;
    if text.trim().is_empty() {
        return Err("This file is empty. Select another file.");
    }
    if text.lines().any(has_secret) {
        return Err(SECRET);
    }
    let text = without_paths(&text, home);
    // The replacement can be longer than the path.
    if text.len() > MAX_INPUT {
        return Err(TOO_LARGE);
    }
    Ok(text)
}

/// Files that exist to hold a credential.
fn for_secrets(name: &str) -> bool {
    let name = name.to_lowercase();
    let whole = [
        ".netrc",
        "_netrc",
        ".npmrc",
        ".pypirc",
        ".pgpass",
        ".git-credentials",
        ".htpasswd",
        "auth.json",
        "credentials",
        "credentials.json",
        ".credentials.json",
    ];
    let ends = [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".keystore",
        ".jks",
        ".kdbx",
        ".ppk",
    ];
    whole.contains(&name.as_str())
        || name == ".env"
        || name.starts_with(".env.")
        || name.starts_with("id_") && !name.contains('.')
        || ends.iter().any(|end| name.ends_with(end))
}

fn token(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_-./+=~".contains(c)
}
/// How long the token is at the start of the text.
fn run(text: &str) -> usize {
    text.find(|c| !token(c)).unwrap_or(text.len())
}

fn has_secret(line: &str) -> bool {
    /// What tokens of well-known services begin with, and their least length.
    const PREFIXES: [(&str, usize); 21] = [
        ("sk-", 20),
        ("sk_live_", 20),
        ("rk_live_", 20),
        ("sk_test_", 20),
        ("ghp_", 20),
        ("gho_", 20),
        ("ghu_", 20),
        ("ghs_", 20),
        ("ghr_", 20),
        ("github_pat_", 20),
        ("glpat-", 20),
        ("xoxb-", 15),
        ("xoxp-", 15),
        ("xoxa-", 15),
        ("xoxs-", 15),
        ("AKIA", 20),
        ("ASIA", 20),
        ("AIza", 30),
        ("npm_", 30),
        ("hf_", 30),
        ("ya29.", 20),
    ];
    if line.contains("-----BEGIN") && line.contains("PRIVATE KEY") {
        return true;
    }
    // A token can follow a name, as in `KEY=sk-...`.
    for word in line.split(|c| c == '=' || !token(c)) {
        let known =
            |(prefix, least): &(&str, usize)| word.starts_with(prefix) && word.len() >= *least;
        // A signed web token has three parts, of which the first is JSON.
        let signed = word.starts_with("eyJ") && word.len() > 30 && word.contains('.');
        if PREFIXES.iter().any(known) || signed {
            return true;
        }
    }
    let lower = line.to_ascii_lowercase();
    for scheme in ["bearer ", "basic "] {
        let after = lower.split(scheme).skip(1);
        let long =
            |text: &str| run(text) >= 16 && text[..run(text)].bytes().any(|b| b.is_ascii_digit());
        if after.into_iter().any(long) {
            return true;
        }
    }
    in_address(line) || assigned(line)
}

/// `scheme://user:password@host`
fn in_address(line: &str) -> bool {
    line.split("://").skip(1).any(|rest| {
        let end = rest.find(|c: char| c.is_whitespace() || "/\"'<>".contains(c));
        let place = &rest[..end.unwrap_or(rest.len())];
        let user = place.rsplit_once('@').map(|(user, _)| user);
        user.and_then(|user| user.split_once(':'))
            .is_some_and(|(_, password)| !password.is_empty())
    })
}

/// A value after a name such as `password` or `API_KEY`. Code that only names
/// one, such as `token = next()`, has no literal value.
fn assigned(line: &str) -> bool {
    const NAMES: [&str; 11] = [
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "apikey",
        "api_key",
        "api-key",
        "access_key",
        "private_key",
        "accountkey",
    ];
    let lower = line.to_ascii_lowercase();
    NAMES.iter().any(|name| {
        lower.match_indices(name).any(|(at, _)| {
            // The rest of a longer name, such as `TOKEN_VALUE`.
            let after = &line[at..];
            let word = |c: char| c.is_ascii_alphanumeric() || "_-".contains(c);
            let end = after.find(|c| !word(c)).unwrap_or(after.len());
            let shouted = !after[..end].contains(|c: char| c.is_ascii_lowercase());
            let rest = after[end..].trim_start_matches(['"', '\'']).trim_start();
            let Some(value) = rest.strip_prefix([':', '=']) else {
                return false;
            };
            let value = value.trim_start_matches(['=', '>', ':']).trim_start();
            let quoted = value.starts_with(['"', '\'', '`']);
            let value = value.trim_start_matches(['"', '\'', '`']);
            let end = value.find(|c: char| c.is_whitespace() || "\"'`,;".contains(c));
            let value = &value[..end.unwrap_or(value.len())];
            let literal = !value.contains(['(', '[', '{', '<', '$', '%', '*']);
            let digit = value.contains(|c: char| c.is_ascii_digit());
            literal && value.len() >= 8 && (quoted || shouted || digit)
        })
    })
}

/// Whether a path that begins here shows something about this computer or its
/// user, and how long its beginning is.
fn private_start(text: &str, before: Option<char>) -> Option<usize> {
    const ROOTS: [&str; 9] = [
        "/users/",
        "/home/",
        "/root/",
        "/volumes/",
        "/private/",
        "/var/folders/",
        "/mnt/",
        "/media/",
        "~/",
    ];
    // Not in the middle of a name, such as `src/home/page`.
    if before.is_some_and(|c| c.is_alphanumeric() || "_-.~".contains(c)) {
        return None;
    }
    let start = |root: &&str| {
        let head = text.get(..root.len());
        head.is_some_and(|head| head.eq_ignore_ascii_case(root))
    };
    if let Some(root) = ROOTS.iter().find(|root| start(root)) {
        return Some(root.len());
    }
    let mut chars = text.chars();
    let (drive, colon, slash) = (chars.next(), chars.next(), chars.next());
    if drive.is_some_and(|c| c.is_ascii_alphabetic())
        && colon == Some(':')
        && matches!(slash, Some('\\' | '/'))
    {
        return Some(3);
    }
    // A Windows network folder.
    let share = text.strip_prefix("\\\\")?;
    let named = share.starts_with(|c: char| c.is_ascii_alphanumeric());
    (named && share.contains('\\')).then_some(2)
}

/// Replaces private paths, each from its beginning to its end.
fn without_paths(text: &str, home: Option<&Path>) -> String {
    // The home folder in every form in which a tool writes it. Its beginning
    // is left out, so that `a/Users/name` in a diff is found as well.
    let home = home.and_then(Path::to_str).unwrap_or_default();
    let home = home.trim_start_matches('/').trim_end_matches(['/', '\\']);
    let homes = if home.len() > 3 {
        vec![
            home.to_owned(),
            home.replace('\\', "/"),
            home.replace('\\', "\\\\"),
        ]
    } else {
        vec![]
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut before = None;
    while let Some(next) = rest.chars().next() {
        let own = homes.iter().find(|home| {
            let head = rest.get(..home.len());
            head.is_some_and(|head| head.eq_ignore_ascii_case(home))
        });
        let start = own.map(String::len).or_else(|| private_start(rest, before));
        let Some(start) = start else {
            out.push(next);
            before = Some(next);
            rest = &rest[next.len_utf8()..];
            continue;
        };
        // In quotes a path can have spaces.
        let quote = before.filter(|c| "\"'`".contains(*c));
        let line = rest.find(['\n', '\r']).unwrap_or(rest.len());
        let tail = &rest[start..line.max(start)];
        let quoted = quote.and_then(|quote| tail.find(quote));
        let end = quoted
            .or_else(|| tail.find(|c: char| c.is_whitespace() || "\"'`<>|,;:()[]{}".contains(c)));
        let end = start + end.unwrap_or(tail.len());
        out.push_str(PRIVATE_PATH);
        before = Some(']');
        rest = &rest[end..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cleaned(text: &str) -> Result<String, Refused> {
        clean(text.into(), Some(Path::new("/srv/people/marker")))
    }

    #[test]
    fn a_file_with_a_credential_is_refused() {
        for text in [
            "-----BEGIN OPENSSH PRIVATE KEY-----",
            "+const key = 'sk-synthetic0123456789abcdef';",
            "KEY=ghp_synthetic0123456789abcdefghij",
            "id AKIASYNTHETIC0123456 used",
            "Authorization: Bearer synthetic0123456789",
            "postgres://user:synthetic@localhost/db",
            "DB_PASSWORD=synthetic",
            "  \"client_secret\": \"synthetic-value\",",
            "+  api_key: abcd1234efgh",
            "x eyJhbGciOiJub25lIn0.eyJzeW50aGV0aWMiOjF9.c2lnbmF0dXJl",
        ] {
            assert_eq!(cleaned(&format!("fine\n{text}\n")), Err(SECRET), "{text}");
        }
        for name in [
            ".env",
            ".env.local",
            "id_ed25519",
            "server.PEM",
            "auth.json",
        ] {
            assert!(for_secrets(name), "{name}");
        }
    }

    #[test]
    fn private_paths_are_replaced_and_code_stays_as_it_is() {
        let code = "--- a/src/home/page.tsx\n+++ b/src/Users/list.rs\n+let token = parser.next_token();\n\
                    +password: String,\n see https://example.com/home/ and /dev/null at 12:30\n";
        assert_eq!(cleaned(code).unwrap(), code);
        for (text, expected) in [
            ("at /Users/marker/x.rs:12:3", "at [private path]:12:3"),
            ("\"/home/marker/My Files/x\" ok", "\"[private path]\" ok"),
            ("file:///home/marker/x", "file://[private path]"),
            ("--- a/srv/people/marker/x.rs", "--- a/[private path]"),
            ("(C:\\Users\\marker\\x.rs)", "([private path])"),
            ("\"C:\\\\Users\\\\marker\\\\x\"", "\"[private path]\""),
            ("in \\\\server\\marker\\x", "in [private path]"),
            ("~/marker/x", "[private path]"),
        ] {
            assert_eq!(cleaned(text).unwrap(), expected);
        }
    }

    #[test]
    fn only_one_bounded_text_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            fs::write(&path, bytes).unwrap();
            path
        };
        let text = "a".repeat(MAX_INPUT);
        let most = read(&file("report.txt", text.as_bytes()), None)
            .ok()
            .unwrap();
        assert_eq!(
            (most.file.as_str(), most.body),
            ("report.txt", text.clone())
        );
        let refused = |path: &Path| read(path, None).err().unwrap();
        let larger = file("larger.txt", format!("{text}a").as_bytes());
        assert!(refused(&larger).contains("too large"));
        assert!(refused(&file("binary", b"a\0b")).contains("not a text file"));
        assert!(refused(&file("empty", b" \n")).contains("empty"));
        assert!(refused(dir.path()).contains("cannot be read"));
        assert!(refused(&dir.path().join("gone")).contains("cannot be read"));
        #[cfg(unix)]
        {
            let link = dir.path().join("notes.txt");
            std::os::unix::fs::symlink(file(".env", b"harmless"), &link).unwrap();
            assert_eq!(refused(&link), SECRET);
        }
    }
}
