import { z } from "zod";

const missing = z.enum(["not_reported", "not_applicable", "unsupported", "signed_out", "unverified", "expired", "offline"]);
function field<T extends z.ZodType>(type: T) {
  return z.union([z.strictObject({ known: type }), z.strictObject({ missing })]);
}

const id = z.guid();
const account = z.strictObject({ billing_account: id, workspace: id });
const source = field(z.enum(["cli", "app_server", "status_line"]));
const instant = field(z.iso.datetime().regex(/T\d\d:\d\d:\d\d(\.\d{1,9})?Z$/));
const native = z.strictObject({
  unit: z.enum(["requests", "tokens", "credits"]),
  used: z.number().nonnegative(),
  limit: field(z.number().nonnegative()),
});
const usage = z.union([
  z.strictObject({ percentage: z.strictObject({
    used: z.number().min(0).max(100), native: field(native),
  }) }),
  z.strictObject({ native: z.strictObject({ units: native, percentage_missing: missing }) }),
]);

export const meterV1 = z.strictObject({
  id, source,
  observed_at: instant,
  freshness: z.union([z.literal("fresh"), z.strictObject({ stale: missing }), z.strictObject({ unavailable: missing })]),
  period: field(z.enum(["short", "weekly", "monthly", "other"])),
  scope: field(z.union([z.enum(["account", "workspace", "shared"]), z.strictObject({ model_group: z.string() })])),
  rule: field(z.enum(["first_use", "fixed", "rolling", "unknown"])),
  duration_seconds: field(z.uint32().positive()),
  reset_at: instant,
  reading: field(z.strictObject({
    usage, window: z.enum(["active", "inactive", "exhausted", "unknown"]),
  })),
});

export const snapshotV1 = z.strictObject({
  version: z.literal("v1"),
  installation: z.strictObject({
    id, provider: z.enum(["codex", "claude_code", "open_code"]), cli_version: field(z.string()),
  }),
  source, observed_at: instant,
  account: field(account),
  label: field(z.string()),
  plan: field(z.string()),
  auth: field(z.enum(["subscription", "chat_gpt", "api_key", "bedrock", "gateway", "signed_out", "other"])),
  billing: field(z.enum(["subscription", "metered", "mixed", "unknown"])),
  pools: field(z.array(z.strictObject({
    allowance: id, identity: z.enum(["verified", "user_linked", "unresolved"]),
    meters: field(z.array(meterV1)),
  }))),
});

const support = z.strictObject({
  evidence: z.enum(["verified", "documented", "untested", "unknown", "unavailable"]),
  reason: z.string(),
  instead: z.string(),
});
const adapterProblem = z.union([
  z.enum(["expired_login", "permission_denied", "incompatible_cli", "timeout", "unavailable_field",
    "unsupported", "account_changed", "cancelled", "offline", "not_a_subscription"]),
  z.strictObject({ throttled: z.strictObject({ retry_after: z.strictObject({
    secs: z.int().nonnegative(), nanos: z.int().nonnegative(),
  }).nullable() }) }),
]);

/** The checked providers. A refresh publishes this after each change. */
export const subscriptionsV1 = z.strictObject({
  version: z.literal("v1"),
  revision: z.int().nonnegative(),
  subscriptions: z.array(z.strictObject({
    provider: z.enum(["codex", "claude_code", "open_code"]),
    passive: z.boolean(),
    snapshot: snapshotV1.nullable(),
    problem: z.union([z.strictObject({ provider: adapterProblem }), z.literal("not_saved")]).nullable(),
    held: z.array(z.strictObject({
      allowance: id,
      possible_duplicates: z.array(z.strictObject({ account, allowance: id })),
    })),
  })),
});

const providerId = z.enum(["codex", "claude_code", "open_code"]);
const utc = z.iso.datetime();

/** What else can be used during a wait. Nothing holds from its `until` on. */
export const suggestionsV1 = z.strictObject({
  waiting: z.array(z.strictObject({ provider: providerId, reset: utc.nullable(), until: utc })),
  available: z.array(z.strictObject({
    provider: providerId, reserve: z.int().min(0).max(100), read_at: utc, reset: utc.nullable(), until: utc,
  })),
});
const cliProblem = z.strictObject({ broken: z.enum(["unknown_wrapper", "node_missing"]) });
/** Why a CLI can’t be used. */
export const unusableV1 = z.union([
  z.enum(["missing", "choice_missing", "unsafe_location", "needs_confirmation"]), cliProblem,
]);

/** What the user decided in setup. Null means not yet. */
export const setupStateV1 = z.strictObject({
  finished: z.boolean(),
  connections: z.array(z.strictObject({ provider: providerId, connected: z.boolean().nullable() })),
});
export const decisionV1 = z.strictObject({ saved: z.boolean() });

/** The installations of one provider. The host takes back only the ID. */
export const installationsV1 = z.array(z.strictObject({
  id, provider: providerId,
  path: z.string(), resolved: z.string(),
  kind: z.string().nullable(),
  status: z.union([z.enum(["ready", "needs_confirmation"]), cliProblem]),
  version: z.string().nullable(),
  in_use: z.boolean(),
}));

/** Why a check has no answer. */
export const notReadV1 = z.strictObject({ again_at: z.iso.datetime().nullable() });

const checked = <T extends z.ZodType>(problem: T) => z.strictObject({
  version: z.string().nullable(),
  sign_in: support,
  limits: support,
  answer: z.union([
    z.strictObject({ no_cli: unusableV1 }),
    z.strictObject({ failed: adapterProblem }),
    z.strictObject({ read: z.strictObject({
      snapshot: snapshotV1, limits_problem: problem.nullable(),
    }) }),
  ]),
});

export const codexV1 = checked(adapterProblem);
export const claudeV1 = checked(z.enum(["older_cli", "unavailable", "waiting", "sign_in_changed", "sign_in_unclear", "storage_failed"]));

/** What is set up in OpenCode. It proves no subscription. */
export const openCodeV1 = checked(z.strictObject({ go: z.boolean(), zen: z.boolean(), others: z.array(z.string()) }));

/** Claude Code's status line now, and as each change would leave it. */
export const setupV1 = z.strictObject({
  file: z.string(),
  installed: z.enum(["no", "yes", "elsewhere", "by_hand"]),
  current: z.string().nullable(),
  with_helper: z.string().nullable(),
  without_helper: z.string().nullable(),
  can_add: z.boolean(),
  can_remove: z.boolean(),
  problem: z.enum(["managed", "disabled", "helper_missing", "linked", "read_only", "unreadable",
    "not_a_command", "windows_shell"]).nullable(),
  shown: id,
});
export const refusedV1 = z.enum(["outdated", "not_possible", "failed"]);

const poolId = z.strictObject({ account, allowance: id });
/** `at` is exact. The rest is what a clock shows in the schedule’s zone. */
const moment = z.strictObject({ at: utc, date: z.iso.date(), time: z.string() });
const explanation = z.strictObject({ reason: z.string(), instead: z.string() });
const timeline = z.strictObject({
  stretches: z.array(z.strictObject({
    activity: z.enum(["working", "waiting", "break"]), from: moment, until: moment, seconds: z.int().nonnegative(),
  })),
  wait_minutes: z.int().nonnegative(),
});

/** What the schedule form holds. The host checks all of it. */
const scheduleFormV1 = z.strictObject({
  provider: providerId, zone: z.string(),
  weekdays: z.array(z.boolean()).length(7),
  start: z.string(), end: z.string(),
  breaks: z.array(z.strictObject({ start: z.string(), end: z.string() })),
  days_off: z.array(z.string()),
  request: z.string().nullable(),
  active_minutes: z.string(), reserve: z.string(), message: z.string(), reminder: z.boolean(),
});

/** The next workdays, calculated by the host from what it has already read. */
export const previewV1 = z.strictObject({
  learning: z.strictObject({
    sessions: z.int().nonnegative(), excluded: z.int().nonnegative(),
    dates: z.tuple([z.iso.date(), z.iso.date()]).nullable(),
    spread: z.tuple([z.int().positive(), z.int().positive()]).nullable(),
    recommendation: z.strictObject({
      request: moment, minutes: z.int().positive().max(1440), saved: z.int().positive(),
      range: z.tuple([z.int(), z.int()]),
    }).nullable(),
  }).optional(),
  days: z.array(z.strictObject({
    date: z.iso.date(),
    free: z.enum(["day_off", "skipped"]).nullable(),
    hours: z.tuple([moment, moment]).nullable(),
    request: moment.nullable(), helps: z.boolean(), first_reset: moment.nullable(),
    estimate: z.strictObject({ regular: timeline, scheduled: timeline, saved_minutes: z.int().nonnegative() }).nullable(),
    note: explanation.nullable(), adjustments: z.array(z.string()),
  })),
  limits: explanation.nullable(),
  read_at: utc.nullable(), reset: moment.nullable(), period_minutes: z.int().nonnegative().nullable(),
  check: z.strictObject({
    request: moment, permission: explanation.nullable(),
    temporary: z.array(explanation), changeable: z.array(explanation),
    limitation: z.array(explanation), over: z.array(explanation),
  }).nullable(),
});

const uses = z.array(z.strictObject({
  provider: providerId, label: field(z.string()), plan: field(z.string()),
  seen: z.boolean(), locked: explanation.nullable(),
}));

export const schedulesV1 = z.strictObject({
  readable: z.boolean(), unsaved: z.boolean(), zone: z.string().nullable(),
  grace_minutes: z.int().nonnegative(),
  subscriptions: z.array(z.strictObject({
    pool: poolId,
    uses,
    model_groups: z.array(z.string()),
    form: scheduleFormV1,
    saved: z.strictObject({
      revision: z.int().positive(), complete: z.boolean(), enabled: z.boolean(), outdated: z.boolean(),
      skipped: z.iso.date().nullable(),
      next: z.strictObject({ work_date: z.iso.date(), request: moment }).nullable(),
      obstacles: z.array(explanation), preview: previewV1.nullable(),
      reminder: z.strictObject({ on: z.boolean(), next: moment.nullable(), why: explanation.nullable() }).nullable(),
    }).nullable(),
  })),
  unplanned: z.array(z.strictObject({ provider: providerId, why: explanation })),
});

/** Why a schedule was not changed. */
export const scheduleRefusedV1 = z.union([
  z.enum(["outdated", "not_saved", "moved"]),
  z.strictObject({ problems: z.array(z.strictObject({ field: z.string(), text: z.string() })) }),
  z.strictObject({ not_possible: z.array(explanation) }),
]);

const taskKind = z.enum(["review_diff", "summarize_report", "draft_test_plan"]);
const queueAccount = z.strictObject({
  provider: providerId, pool: poolId, label: field(z.string()), plan: field(z.string()), model_groups: z.array(z.string()),
});
/** What the user typed. The host checks it. */
const queueLimitsV1 = z.strictObject({
  reset_minutes: z.string(), short_left: z.string(), idle_minutes: z.string(), long_left: z.string(), result_days: z.string(),
});
/** The queued tasks in order, and what blocks each one. It holds no data that a task sends or gets. */
export const queueV1 = z.strictObject({
  on: z.boolean(), limits: queueLimitsV1,
  margin_minutes: z.int().nonnegative(), most_minutes: z.int().positive(), most_bytes: z.int().positive(),
  accounts: z.array(queueAccount),
  tasks: z.array(z.strictObject({
    id: z.int().positive(), kind: taskKind, provider: providerId, pool: poolId, account: queueAccount.nullable(),
    minutes: z.int().positive(), file: z.string(),
    approved: z.boolean(), paused: z.boolean(), cancelled: z.boolean(), has_result: z.boolean(),
    running: z.boolean(), outcome: z.enum(["accepted", "failed", "uncertain"]).nullable(),
    blocked: z.array(explanation),
  })),
  first: z.int().positive().nullable(), checked_at: utc,
});
/** Exactly what one task would send. */
export const queuePackageV1 = z.strictObject({
  digest: z.string().regex(/^[0-9a-f]{64}$/), text: z.string(), bytes: z.int().positive(), replaced: z.int().nonnegative(),
});
/** What a model wrote. Show it only as plain text. */
export const queueResultV1 = z.strictObject({ at: utc, cut: z.boolean(), text: z.string() });

const outcome = z.enum(["open", "accepted", "confirmed", "uncertain", "skipped", "failed", "blocked"]);
/** Requests that ran or did not, the newest first. The clock is that of the schedule’s zone at that time. */
export const activityV1 = z.strictObject({
  rows: z.array(z.strictObject({
    /** Only for a queued task. */
    task: taskKind.nullable(),
    provider: providerId.nullable(), uses, work_date: z.iso.date(), zone: z.string(),
    planned: moment, sent: moment.nullable(), reset: moment.nullable(),
    outcome, why: explanation,
  })),
  more: z.boolean(),
});

/** Reminders that still help. The host drops the others. */
export const noticesV1 = z.array(z.strictObject({
  number: z.int().positive(), event: z.enum(["start", "reset", "sign_in", "blocked"]),
  provider: providerId, label: field(z.string()), zone: z.string(), at: moment,
  text: z.string(), instead: z.string(), handed: z.boolean(),
}));
export const reminderChoicesV1 = z.strictObject({
  quiet: z.tuple([z.string(), z.string()]).nullable(), details: z.boolean(),
  retention_days: z.int().nonnegative(),
  access: z.enum(["granted", "denied", "unknown", "no_service"]),
});

export type ActivityV1 = z.infer<typeof activityV1>;
export type OutcomeV1 = z.infer<typeof outcome>;
export type NoticesV1 = z.infer<typeof noticesV1>;
export type ReminderChoicesV1 = z.infer<typeof reminderChoicesV1>;
export type SchedulesV1 = z.infer<typeof schedulesV1>;
export type ScheduleFormV1 = z.infer<typeof scheduleFormV1>;
export type PreviewV1 = z.infer<typeof previewV1>;
export type ScheduleRefusedV1 = z.infer<typeof scheduleRefusedV1>;
export type ExplanationV1 = z.infer<typeof explanation>;
export type MomentV1 = z.infer<typeof moment>;
export type ProviderIdV1 = z.infer<typeof providerId>;
export type UnusableV1 = z.infer<typeof unusableV1>;
export type SetupStateV1 = z.infer<typeof setupStateV1>;
export type InstallationsV1 = z.infer<typeof installationsV1>;
export type CodexV1 = z.infer<typeof codexV1>;
export type ClaudeV1 = z.infer<typeof claudeV1>;
export type OpenCodeV1 = z.infer<typeof openCodeV1>;
export type SetupV1 = z.infer<typeof setupV1>;
export type RefusedV1 = z.infer<typeof refusedV1>;
export type SubscriptionsV1 = z.infer<typeof subscriptionsV1>;
export type SuggestionsV1 = z.infer<typeof suggestionsV1>;
export type ProblemV1 = z.infer<typeof adapterProblem>;
export type SnapshotV1 = z.infer<typeof snapshotV1>;
export type MeterV1 = z.infer<typeof meterV1>;
export type AccountRefV1 = z.infer<typeof account>;
export type QueueV1 = z.infer<typeof queueV1>;
export type QueueLimitsV1 = z.infer<typeof queueLimitsV1>;
export type QueuePackageV1 = z.infer<typeof queuePackageV1>;
export type QueueResultV1 = z.infer<typeof queueResultV1>;
export type TaskKindV1 = z.infer<typeof taskKind>;
export type QueueTaskFormV1 = { kind: z.infer<typeof taskKind>; provider: ProviderIdV1; pool: PoolIdV1; minutes: string };
export type PoolIdV1 = { account: AccountRefV1; allowance: string };
