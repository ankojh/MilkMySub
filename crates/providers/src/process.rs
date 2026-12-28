//! Bounded child processes. Output stays in memory and is never logged.
use crate::launch::{Executable, empty_folder};
use mms_domain::ProviderId;
use process_wrap::std::{ChildWrapper, CommandWrap, KillOnDrop};
use serde::Serialize;
use std::{
    env,
    ffi::OsString,
    fmt,
    io::{BufRead, BufReader, Read, Write},
    process::{Command, ExitStatus, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel},
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(10);
/// How long to read after exit, if a detached process still holds the pipe.
const DRAIN: Duration = Duration::from_millis(500);

/// Every operation the app can run. Adapters add theirs here.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Version,
    /// Sign-in, plan and limits. Never a prompt.
    ReadAccount,
    /// Sends the user's message. Refused right before the CLI would run unless
    /// the provider is cleared. Anything that can send must use this.
    Start,
    /// Sends the approved input of a queued task. Refused in the same place
    /// unless the provider is cleared for starts and also for tasks.
    Job,
}

impl Operation {
    /// Whether it can reach a model.
    fn sends(self) -> bool {
        match self {
            Self::Version | Self::ReadAccount => false,
            Self::Start | Self::Job => true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Succeeded,
    Failed,
    /// The provider is not cleared for automatic starts, or not for tasks.
    NotCleared,
    Malformed,
    Unavailable,
    TimedOut,
    Cancelled,
    TooMuchOutput,
}

/// The only record of a run that may be kept or shown.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Diagnostic {
    pub provider: ProviderId,
    pub operation: Operation,
    pub outcome: Outcome,
    pub elapsed_ms: u64,
    pub version: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunError {
    pub outcome: Outcome,
    /// False guarantees that the CLI never ran.
    pub started: bool,
}

pub struct Call<'a> {
    pub operation: Operation,
    /// Passed to the program one by one, never joined into a command line.
    pub args: &'a [OsString],
    pub input: &'a [u8],
    pub timeout: Duration,
    /// Limit for stdout and stderr together.
    pub max_output: usize,
}

pub struct Output {
    /// None when a signal ended the process.
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Raw output can hold account data, so it has no printable form.
impl fmt::Debug for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Output")
            .field("code", &self.code)
            .finish_non_exhaustive()
    }
}

/// Settings a CLI needs to find its own sign-in and reach the network. API
/// keys are left out on purpose: they could move a request to paid billing.
const ENVIRONMENT: &[&str] = &[
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TZ",
    "TMPDIR",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "CODEX_HOME",
    "CLAUDE_CONFIG_DIR",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
    "SystemRoot",
    "SystemDrive",
    "windir",
    "ComSpec",
    "PATHEXT",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "ProgramData",
    "ProgramFiles",
    "ProgramFiles(x86)",
    "ProgramW6432",
];

/// A CLI and everything it started, in its own empty folder. Unix uses a
/// process group and Windows a job object, joined before the CLI can run.
struct Tree {
    child: Option<Box<dyn ChildWrapper>>,
    _folder: tempfile::TempDir,
}

impl Tree {
    /// The only place that starts a CLI, so the lock is here as well as in the
    /// decision. One mistake elsewhere cannot send.
    fn spawn(
        executable: &Executable,
        operation: Operation,
        args: &[OsString],
    ) -> Result<Self, Outcome> {
        let provider = executable.provider;
        if operation.sends() && !executable.permission.allows(provider) {
            return Err(Outcome::NotCleared);
        }
        if operation == Operation::Job && !executable.job_permission.allows(provider) {
            return Err(Outcome::NotCleared);
        }
        Self::launch(executable, operation, args).ok_or(Outcome::Unavailable)
    }

    fn launch(executable: &Executable, operation: Operation, args: &[OsString]) -> Option<Self> {
        let folder = empty_folder().ok()?;
        let mut command = Command::new(&executable.program);
        command
            .args(&executable.script)
            .args(args)
            .current_dir(folder.path())
            .env_clear()
            .envs(
                ENVIRONMENT
                    .iter()
                    .filter_map(|k| Some((k, env::var_os(k)?))),
            )
            .env("PATH", &executable.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if operation == Operation::ReadAccount && executable.provider == ProviderId::ClaudeCode {
            // Reset times from `/usage` carry no offset, so force UTC.
            command.env("TZ", "UTC");
        }
        if operation.sends() && executable.provider == ProviderId::ClaudeCode {
            command.envs(crate::claude::START_ENV.iter().copied());
        }
        if operation.sends() && executable.provider == ProviderId::OpenCode {
            // XDG_CONFIG_HOME alone still loads ~/.opencode (including MCP).
            // Keep the CLI's existing data directory for its saved login.
            let data = env::var_os("XDG_DATA_HOME")
                .map(std::path::PathBuf::from)
                .or_else(|| env::home_dir().map(|home| home.join(".local/share")))?;
            if !data.is_absolute() {
                return None;
            }
            let root = folder.path();
            command
                .envs(crate::opencode::START_ENV.iter().copied())
                .env("HOME", root.join("home"))
                .env("USERPROFILE", root.join("home"))
                .env("XDG_CONFIG_HOME", root.join("config"))
                .env("XDG_CACHE_HOME", root.join("cache"))
                .env("XDG_STATE_HOME", root.join("state"))
                .env("XDG_DATA_HOME", data);
        }
        let mut command = CommandWrap::from(command);
        #[cfg(unix)]
        command.wrap(process_wrap::std::ProcessGroup::leader());
        #[cfg(windows)]
        command
            .wrap(process_wrap::std::CreationFlags(0x0800_0000)) // CREATE_NO_WINDOW
            .wrap(process_wrap::std::JobObject);
        // Last, so that `leader` can count the layers.
        command.wrap(KillOnDrop);
        // The file may have been replaced since it was checked.
        if !executable.unchanged() {
            return None;
        }
        Some(Self {
            child: Some(command.spawn().ok()?),
            _folder: folder,
        })
    }

    fn child(&mut self) -> &mut dyn ChildWrapper {
        self.child.as_mut().expect("running tree").as_mut()
    }

    /// The CLI's own exit, even while something it started keeps running.
    fn poll(&mut self) -> Option<ExitStatus> {
        let leader = self.child().inner_mut().inner_mut();
        leader.try_wait().ok().flatten()
    }

    /// Kill what is left and wait for it. Runs once: afterwards the process
    /// group number may belong to something else.
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.start_kill();
            let _ = child.wait();
            // Unwrapping skips the second kill in `KillOnDrop`.
            drop(child.into_inner());
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        self.stop();
    }
}

enum Chunk {
    Out(Vec<u8>),
    Err(Vec<u8>),
}

fn pump(mut from: impl Read + Send + 'static, to: SyncSender<Chunk>, wrap: fn(Vec<u8>) -> Chunk) {
    thread::spawn(move || {
        let mut buffer = [0; 8192];
        while let Ok(n @ 1..) = from.read(&mut buffer) {
            if to.send(wrap(buffer[..n].to_vec())).is_err() {
                break;
            }
        }
    });
}

/// Run once and collect the output. Blocks, so call it off the UI thread.
pub fn run(
    executable: &Executable,
    call: &Call<'_>,
    cancelled: &dyn Fn() -> bool,
) -> (Result<Output, RunError>, Diagnostic) {
    let began = Instant::now();
    let result = collect(executable, call, cancelled, began);
    let outcome = match &result {
        Ok(output) if output.code == Some(0) => Outcome::Succeeded,
        Ok(_) => Outcome::Failed,
        Err(error) => error.outcome,
    };
    let diagnostic = Diagnostic {
        provider: executable.provider,
        operation: call.operation,
        outcome,
        elapsed_ms: began.elapsed().as_millis() as u64,
        version: executable.version.clone(),
    };
    (result, diagnostic)
}

fn collect(
    executable: &Executable,
    call: &Call<'_>,
    cancelled: &dyn Fn() -> bool,
    began: Instant,
) -> Result<Output, RunError> {
    let before = |outcome| RunError {
        outcome,
        started: false,
    };
    let after = |outcome| RunError {
        outcome,
        started: true,
    };
    if cancelled() {
        return Err(before(Outcome::Cancelled));
    }
    let mut tree = Tree::spawn(executable, call.operation, call.args).map_err(before)?;
    let (send, chunks) = sync_channel(8);
    if let Some(stdout) = tree.child().stdout().take() {
        pump(stdout, send.clone(), Chunk::Out);
    }
    if let Some(stderr) = tree.child().stderr().take() {
        pump(stderr, send, Chunk::Err);
    }
    if let Some(mut stdin) = tree.child().stdin().take() {
        let input = call.input.to_vec();
        thread::spawn(move || stdin.write_all(&input));
    }
    let mut output = Output {
        code: None,
        stdout: vec![],
        stderr: vec![],
    };
    let mut exited = None;
    loop {
        let closed = match chunks.recv_timeout(POLL) {
            Ok(chunk) => {
                match chunk {
                    Chunk::Out(bytes) => output.stdout.extend(bytes),
                    Chunk::Err(bytes) => output.stderr.extend(bytes),
                }
                if output.stdout.len() + output.stderr.len() > call.max_output {
                    return Err(after(Outcome::TooMuchOutput));
                }
                false
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => true,
        };
        if let Some(at) = exited {
            if closed || Instant::now() >= at + DRAIN {
                return Ok(output);
            }
            continue;
        }
        if let Some(status) = tree.poll() {
            tree.stop();
            output.code = status.code();
            exited = Some(Instant::now());
        } else if cancelled() {
            return Err(after(Outcome::Cancelled));
        } else if began.elapsed() >= call.timeout {
            return Err(after(Outcome::TimedOut));
        } else if closed {
            thread::sleep(POLL);
        }
    }
}

/// A running CLI that exchanges one message per line. Dropping it kills the
/// whole process tree.
pub struct Session {
    tree: Tree,
    input: SyncSender<Vec<u8>>,
    lines: Receiver<Result<Vec<u8>, Outcome>>,
    ended: Option<Outcome>,
    began: Instant,
    about: (ProviderId, Operation, Option<String>),
}

impl Session {
    pub fn start(
        executable: &Executable,
        operation: Operation,
        args: &[OsString],
        max_line: usize,
    ) -> Option<Self> {
        let began = Instant::now();
        let mut tree = Tree::spawn(executable, operation, args).ok()?;
        let mut stdin = tree.child().stdin().take()?;
        let stdout = tree.child().stdout().take()?;
        let mut stderr = tree.child().stderr().take()?;
        let (input, queued) = sync_channel::<Vec<u8>>(16);
        thread::spawn(move || {
            for line in queued {
                if stdin.write_all(&line).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        // Read stderr so the CLI never blocks on it, but keep nothing.
        thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::sink()));
        let (send, lines) = sync_channel(16);
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = vec![];
                let limit = max_line as u64 + 1;
                let read = reader.by_ref().take(limit).read_until(b'\n', &mut line);
                let message = match read {
                    Ok(0) | Err(_) => Err(Outcome::Unavailable),
                    Ok(_) if line.pop_if(|last| *last == b'\n').is_some() => Ok(line),
                    Ok(_) if line.len() > max_line => Err(Outcome::TooMuchOutput),
                    // The CLI exited in the middle of a message.
                    Ok(_) => Err(Outcome::Malformed),
                };
                let last = message.is_err();
                if send.send(message).is_err() || last {
                    break;
                }
            }
        });
        Some(Self {
            tree,
            input,
            lines,
            ended: None,
            began,
            about: (executable.provider, operation, executable.version.clone()),
        })
    }

    pub fn diagnostic(&self) -> Diagnostic {
        let (provider, operation, version) = self.about.clone();
        Diagnostic {
            provider,
            operation,
            outcome: self.ended.unwrap_or(Outcome::Succeeded),
            elapsed_ms: self.began.elapsed().as_millis() as u64,
            version,
        }
    }

    fn end(&mut self, outcome: Outcome) -> Outcome {
        self.tree.stop();
        *self.ended.get_or_insert(outcome)
    }

    /// Queue one message. It must not contain a line break.
    pub fn send(&mut self, message: &[u8]) -> Result<(), Outcome> {
        if let Some(outcome) = self.ended {
            return Err(outcome);
        }
        if message.contains(&b'\n') {
            return Err(Outcome::Malformed);
        }
        let line = [message, b"\n"].concat();
        let queued = self.input.try_send(line);
        queued.map_err(|_| self.end(Outcome::Unavailable))
    }

    /// The next message. Any error ends the session and kills the tree.
    pub fn receive(
        &mut self,
        timeout: Duration,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<u8>, Outcome> {
        if let Some(outcome) = self.ended {
            return Err(outcome);
        }
        let began = Instant::now();
        loop {
            let outcome = match self.lines.recv_timeout(POLL) {
                Ok(Ok(line)) => return Ok(line),
                Ok(Err(outcome)) => outcome,
                Err(RecvTimeoutError::Disconnected) => Outcome::Unavailable,
                Err(RecvTimeoutError::Timeout) if cancelled() => Outcome::Cancelled,
                Err(RecvTimeoutError::Timeout) if began.elapsed() >= timeout => Outcome::TimedOut,
                Err(RecvTimeoutError::Timeout) => continue,
            };
            return Err(self.end(outcome));
        }
    }
}
