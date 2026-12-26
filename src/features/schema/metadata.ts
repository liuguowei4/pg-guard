import { createContext, useContext, useMemo, useSyncExternalStore } from "react";
import { api } from "../../api/client";
import type { RelationDetails, Table } from "../../api/types";

export type LoadState = { data: RelationDetails } | { error: string } | "loading";

// Either identifier can contain a dot.
export const relationKey = ({ schema, name }: Table) => JSON.stringify([schema, name]);

export function createMetadata(profileId: string) {
  const entries = new Map<string, LoadState>();
  const listeners = new Set<() => void>();
  let revision = 0;

  function update(key: string, state: LoadState) {
    entries.set(key, state);
    revision++;
    listeners.forEach(notify => notify());
  }

  return {
    profileId,
    subscribe(notify: () => void) {
      listeners.add(notify);
      return () => { listeners.delete(notify); };
    },
    revision: () => revision,
    read: (table: Table) => entries.get(relationKey(table)),
    load(table: Table, force = false) {
      const key = relationKey(table);
      const state = entries.get(key);
      if (state === "loading" || (state && !force)) return;
      update(key, "loading");
      api.describe(profileId, table).then(
        data => update(key, { data }),
        error => update(key, { error: String(error) }),
      );
    },
  };
}

export const MetadataContext = createContext<ReturnType<typeof createMetadata> | null>(null);

export function useMetadata(profileId: string) {
  const shared = useContext(MetadataContext);
  const cache = useMemo(() => shared?.profileId === profileId ? shared : createMetadata(profileId),
    [shared, profileId]);
  useSyncExternalStore(cache.subscribe, cache.revision, cache.revision);
  return cache;
}
