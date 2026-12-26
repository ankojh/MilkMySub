import { expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import payload from "../fixtures/subscriptions-v1.json";
import { onSubscriptions, readSubscriptions, refreshSubscription } from "./desktop";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn(), TauriEvent: {} }));

it("reads the payload that the host documents", async () => {
  vi.mocked(invoke).mockResolvedValue(payload);
  expect(await readSubscriptions()).toEqual(payload);
  expect(await refreshSubscription("codex")).toEqual(payload);
  expect(vi.mocked(invoke).mock.calls).toEqual([
    ["subscriptions"], ["refresh_subscription", { provider: "codex" }],
  ]);
  vi.mocked(invoke).mockResolvedValue({ ...payload, version: "v2" });
  await expect(readSubscriptions()).rejects.toThrow();
});

it("ignores an event that is older than the last one", async () => {
  const changed = vi.fn();
  await onSubscriptions(changed);
  const [name, handler] = vi.mocked(listen).mock.calls[0];
  expect(name).toBe("subscriptions");
  for (const revision of [4, 3, 4, 5]) {
    handler({ event: name, id: 1, payload: { ...payload, revision } });
  }
  expect(changed.mock.calls.map(([value]) => value.revision)).toEqual([4, 5]);
});
