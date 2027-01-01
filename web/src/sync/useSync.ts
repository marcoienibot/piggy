import { useLiveQuery } from "dexie-react-hooks";
import { useCallback, useEffect, useRef } from "react";
import { db } from "./db";
import { Engine } from "./engine";
import { isComplete } from "./outbox";
import { runInOneTab } from "./tabs";

/** Keeps this browser in sync while the component is mounted. Returns a function that stops it at once. */
export function useEngine(offline: boolean, onTrouble: () => void) {
  const engine = useRef<Engine>(undefined);
  const stop = useRef(new AbortController());

  useEffect(() => {
    stop.current = new AbortController();
    const { signal } = stop.current;
    runInOneTab((signal) => {
      engine.current = new Engine({ db, fetch: (...args) => fetch(...args), onTrouble });
      return engine.current.run(signal);
    }, signal).catch(console.error);

    window.addEventListener("online", () => engine.current?.reconnect(), { signal });
    document.addEventListener(
      "visibilitychange",
      () => {
        if (document.visibilityState === "visible") {
          engine.current?.reconnect();
        } else {
          engine.current?.flush();
        }
      },
      { signal },
    );
    return () => stop.current.abort();
  }, [onTrouble]);

  useEffect(() => {
    if (!offline) {
      engine.current?.reconnect();
    }
  }, [offline]);

  return useCallback(() => stop.current.abort(), []);
}

/** How far the user's work got. It is the same in all tabs. */
export function useSyncState() {
  return useLiveQuery(async () => {
    const troubles = await db.meta.where("key").startsWith("trouble:").toArray();
    return {
      waiting: await db.outbox.count(),
      trouble: troubles[0]?.value as string | undefined,
      failures: await db.failures.toArray(),
    };
  });
}

/** See `isComplete`. Undefined while loading. */
export function useIsComplete() {
  return useLiveQuery(() => isComplete(db));
}

/**
 * Asks the browser not to delete the drafts when it runs out of space. Only after the user wrote
 * something, because Firefox shows a question.
 */
export function keepStorage() {
  if (!asked) {
    asked = true;
    navigator.storage?.persist?.().catch(console.error);
  }
}
let asked = false;
