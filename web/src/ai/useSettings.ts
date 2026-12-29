import { useLiveQuery } from "dexie-react-hooks";
import { AI_SETTINGS, type AiSettings, db, getRow, view } from "../sync/db";

/** What the user chose for the AI. `undefined` while loading. */
export function useSettings(): AiSettings | undefined {
  return useLiveQuery(async () => view(await getRow(db, "ai_settings", AI_SETTINGS)) ?? {});
}
