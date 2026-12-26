import { afterEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { RelationDetails } from "../../api/types";
import { createMetadata } from "./metadata";

const table = { schema: "public", name: "orders" };
const details: RelationDetails = { comment: null, columns: [], indexes: [], constraints: [], primaryKey: [] };

afterEach(() => { vi.restoreAllMocks(); });

it("shares in-flight reads and cached failures until an explicit retry", async () => {
  const describe = vi.spyOn(api, "describe").mockRejectedValueOnce("offline").mockResolvedValue(details);
  const cache = createMetadata("local");
  const changes = vi.fn();
  const unsubscribe = cache.subscribe(changes);
  expect(cache.read(table)).toBeUndefined();
  cache.load(table);
  cache.load({ ...table }, true);
  expect(cache.read(table)).toBe("loading");
  await Promise.resolve();
  cache.load(table);
  expect(cache.read(table)).toEqual({ error: "offline" });
  expect(describe).toHaveBeenCalledTimes(1);
  expect(changes).toHaveBeenCalledTimes(2);
  unsubscribe();
  cache.load(table, true);
  await Promise.resolve();
  cache.load(table);
  expect(cache.read(table)).toEqual({ data: details });
  expect(describe).toHaveBeenCalledTimes(2);
  expect(changes).toHaveBeenCalledTimes(2);
});

it("isolates dotted identifiers and ignores results belonging to previous snapshots", async () => {
  const other = { schema: "public.orders", name: "history" };
  const dotted = { schema: "public", name: "orders.history" };
  const previous = createMetadata("local");
  const current = createMetadata("local");
  vi.spyOn(api, "describe").mockResolvedValueOnce({ ...details, comment: "old" }).mockResolvedValue(details);
  previous.load(dotted);
  current.load(other);
  await Promise.resolve();
  expect(current.read(other)).toEqual({ data: details });
  expect(current.read(dotted)).toBeUndefined();
  expect(previous.read(dotted)).toEqual({ data: { ...details, comment: "old" } });
});
