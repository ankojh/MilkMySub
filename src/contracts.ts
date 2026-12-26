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
export const claudeV1 = checked(z.enum(["not_set_up", "waiting", "sign_in_changed", "sign_in_unclear", "storage_failed"]));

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
export type ProblemV1 = z.infer<typeof adapterProblem>;
export type SnapshotV1 = z.infer<typeof snapshotV1>;
export type MeterV1 = z.infer<typeof meterV1>;
export type AccountRefV1 = z.infer<typeof account>;
export type PoolIdV1 = { account: AccountRefV1; allowance: string };
