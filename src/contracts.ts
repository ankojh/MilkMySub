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
  evidence: z.enum(["verified", "documented", "untested", "unknown", "unavailable", "not_permitted"]),
  reason: z.string(),
  instead: z.string(),
});
const problem = z.union([
  z.enum(["expired_login", "permission_denied", "incompatible_cli", "timeout", "unavailable_field",
    "unsupported", "account_changed", "cancelled", "offline"]),
  z.strictObject({ throttled: z.strictObject({ retry_after: z.unknown() }) }),
]);

export const checkedV1 = z.strictObject({
  version: z.string().nullable(),
  sign_in: support,
  limits: support,
  answer: z.union([
    z.strictObject({ no_cli: z.union([
      z.enum(["missing", "unsafe_location", "needs_confirmation"]),
      z.strictObject({ broken: z.enum(["unknown_wrapper", "node_missing"]) }),
    ]) }),
    z.strictObject({ failed: problem }),
    z.strictObject({ read: z.strictObject({
      snapshot: snapshotV1, limits_problem: problem.nullable(),
    }) }),
  ]),
});

export type CheckedV1 = z.infer<typeof checkedV1>;
export type ProblemV1 = z.infer<typeof problem>;
export type SnapshotV1 = z.infer<typeof snapshotV1>;
export type MeterV1 = z.infer<typeof meterV1>;
export type AccountRefV1 = z.infer<typeof account>;
export type PoolIdV1 = { account: AccountRefV1; allowance: string };
