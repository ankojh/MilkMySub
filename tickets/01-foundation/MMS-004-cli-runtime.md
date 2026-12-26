# MMS-004 · Find and run provider CLIs safely on each OS

**Milestone** First release

**Requires** [MMS-002](../01-foundation/MMS-002-contracts.md)

[Ticket index and shared requirements](../README.md)

## Outcome

A desktop launch can find installed CLIs even when the graphical session has a different PATH from a terminal.

## Implementation

1. Implement platform-specific discovery for codex, claude, and opencode. Check PATH, common user install folders, package-manager locations, and an explicit executable override. Support Apple Silicon and Intel paths, Linux user bins, and Windows user installations.
2. Resolve symlinks and identify package-manager shims. Treat the current folder and untrusted search paths as unsafe. Require confirmation for an unfamiliar executable. Show the resolved path before use. Support Windows wrappers through a validated executable and script entry point. Never concatenate shell commands.
3. Probe versions with a timeout. Deduplicate results and cache the selected path and version. Invalidate the cache on replacement or removal. Avoid running the user’s shell initialization scripts.
4. Provide a Rust process runner with typed arguments, controlled environment, empty working directory, bounded stdout and stderr, cancellation, and a deadline. Support framed stdio as well as one-shot commands. Terminate child processes on timeout on all platforms.
5. Keep diagnostics to provider, operation, exit category, elapsed time, and version. Keep raw output in memory only for parsing. Reject unknown operations from the UI.

## Acceptance tests

- [x] Run fixture binaries in paths with spaces and Unicode characters. Test a stale symlink, duplicate installations, a missing executable, and a Windows shim.
- [x] Simulate a hung process, a subprocess, excessive output, malformed text, and cancellation. Verify resource cleanup and a responsive window.
- [x] Pass quotes, command separators, and newlines in a test message. Confirm that the runner launches only the selected executable.
- [x] Prove that a fake executable in a project directory cannot replace the configured CLI. Verify that test secrets never appear in logs.
