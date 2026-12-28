# MMS-035 · The task queue in the running app

**Milestone** After the first release

**Requires** [MMS-034](MMS-034-live-edit.md)

[Ticket index and shared requirements](../README.md)

## Outcome

Manage and review queued tasks on tab 5 of `mms`. Every provider remains blocked from running tasks.

## Implementation

1. Show consent, the switch, limits, task order and all reasons blocking the selected task.
2. Use the shared queue on the engine worker to add, edit, replace, reorder, pause, resume, stop and remove tasks. Confirm destructive actions. Read results as plain text. Match replies to requests and keep drafts separate from fresh readings.
3. Review the prepared copy and its digest together. Show control characters as escapes and require the end to be visible before offering approval. Restart after resizing or a refused approval for a changed digest. Changes to the original file have no effect until the user replaces the copy.
4. Compare the window and terminal app, share CLI formatting and dialog helpers, and document the running app before one-shot commands.

## Acceptance test

- [x] Draw prepared text safely at 80×24 and refuse approval after the saved copy is replaced. Show the new text and digest from the start.

## Verification

Linux, 80×24 pseudo-terminal, temporary data and fake Codex. Checked consent, limits, file errors, adding, scrolling, resizing, refusal, approval, moving, editing, replacing, pausing, resuming, stopping, removal and a synthetic result. Expected and observed model requests were both zero. Native Windows and macOS runs remain unverified.
