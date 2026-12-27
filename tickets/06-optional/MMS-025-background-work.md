# MMS-025 · Run approved read-only jobs within the current period

**Milestone** After the first release

**Requires** [MMS-020](../05-release/MMS-020-integration.md), [MMS-024](../06-optional/MMS-024-queue.md)

[Ticket index and shared requirements](../README.md)

## Outcome

An approved task can use spare allowance without taking priority over the user’s work.

## Implementation

1. Implement an OS idle-time abstraction for macOS, Windows, and Linux. Read elapsed idle time only. Never record keys, pointer positions, active windows, or screen content. Treat unavailable idle data as a reason to skip.
2. Check the queue against current user activity, account, input digest, billing route, all applicable reserves, and measured reset time immediately before dispatch. Require explicit support for enforcing the chosen job limits. Skip when a safe cost or time bound is unavailable.
3. Use a shared pool lock and a separate job attempt key. Start at most one job per pool and period by default. Give interactive work and scheduled starts priority. Never run a job after its window expires.
4. Execute a single tool-free request against the approved input. Disable external tools, filesystem writes, and network actions other than the approved provider request. Never stage, commit, push, send messages to others, or modify the source project.
5. Cancel on user return, pause, deadline, account change, or loss of required safeguards. Record uncertain delivery and explain that cancellation cannot refund usage already consumed. Never retry an uncertain job.
6. Store the result in a dedicated local view with a retention control. Treat model output as untrusted text. Show the outcome in Activity without copying the content.

## Acceptance tests

- [x] Advance an injected clock and idle signal across every boundary. Verify that only one eligible job runs in an already active period.
- [x] Return the user to active state during execution. Confirm cancellation, no further job, and no automatic retry.
- [x] Test unsupported Linux idle detection, a disappearing input, reserve exhaustion, a provider without cost controls, and an ambiguous timeout.
- [x] Verify the approved input digest, no unrelated file access, no shell or tool calls, and an unchanged test repository. An interrupted job must not restart after a reboot.
