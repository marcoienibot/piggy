import { useLiveQuery } from "dexie-react-hooks";
import { type Db, db, type Group, loadNamed } from "../sync/db";

export interface KnownGroup extends Group {
  id: string;
}

/** All groups of accounts, by name. `undefined` while loading. */
export function useGroups(): KnownGroup[] | undefined {
  return useLiveQuery(() => loadGroups());
}

export function loadGroups(from: Db = db): Promise<KnownGroup[]> {
  return loadNamed(from, "group");
}
