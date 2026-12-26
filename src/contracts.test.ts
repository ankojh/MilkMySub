import { expect, it } from "vitest";
import fixtures from "../fixtures/snapshots-v1.json";
import { meterV1, snapshotV1, type SnapshotV1 } from "./contracts";

it.each(Object.entries(fixtures))("round-trips %s", (_, fixture) => {
  const snapshot: SnapshotV1 = snapshotV1.parse(fixture);
  expect(JSON.parse(JSON.stringify(snapshot))).toEqual(fixture);
});

it("rejects invalid units, quantities, timestamps and future versions", () => {
  const meter = fixtures.multi_pool.pools.known[0].meters.known[0];
  for (const used of [-1, 101, NaN, Infinity, -Infinity]) {
    const invalid = structuredClone(meter);
    invalid.reading.known.usage.percentage.used = used;
    expect(meterV1.safeParse(invalid).success).toBe(false);
  }
  for (const known of ["2025-02-29T00:00:00Z", "2026-01-01T12:00:00+01:00", "tomorrow"]) {
    expect(meterV1.safeParse({ ...meter, reset_at: { known } }).success).toBe(false);
  }
  const badUnit = structuredClone(meter);
  const field = badUnit.reading.known.usage.percentage.native;
  if (!("known" in field) || !field.known) throw Error("missing fixture units");
  const native = field.known;
  native.unit = "hours";
  expect(meterV1.safeParse(badUnit).success).toBe(false);
  native.unit = "requests";
  native.used = -1;
  expect(meterV1.safeParse(badUnit).success).toBe(false);
  expect(snapshotV1.safeParse({ ...fixtures.multi_pool, version: "v2" }).success).toBe(false);
});
