import type { ProviderIdV1, TaskKindV1 } from "./contracts";

export const names: Record<ProviderIdV1, string> = { codex: "Codex", claude_code: "Claude Code", open_code: "OpenCode" };

/** The kinds of a queued task. */
export const tasks: Record<TaskKindV1, string> = {
  review_diff: "Review a diff", summarize_report: "Summarize a test report", draft_test_plan: "Draft a test plan",
};
