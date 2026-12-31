import { useCallback, useEffect, useRef, useState } from "react";
import { useOffline } from "./offline";

/**
 * What only the server knows, because sync does not bring it. It is loaded again when `version` changes, and when Piggy
 * can be reached again. Nothing is loaded while `version` is undefined.
 */
export function useLoaded<T>(get: () => Promise<T>, version: string | undefined) {
  const [value, setValue] = useState<T>();
  const [error, setError] = useState("");
  const offline = useOffline();

  // Answers can overtake each other, and only the one to the latest request counts.
  const latest = useRef(0);
  const load = useCallback(async () => {
    latest.current += 1;
    const request = latest.current;
    setError("");
    try {
      const value = await get();
      if (request === latest.current) {
        setValue(value);
      }
    } catch (error) {
      if (request === latest.current) {
        setError(error instanceof Error ? error.message : String(error));
      }
    }
  }, [get]);
  useEffect(() => {
    // One try is enough to say what is wrong.
    if (version !== undefined && !(offline && latest.current > 0)) {
      load();
    }
  }, [load, version, offline]);

  /** For a change that was made here. What was asked before does not know of it. */
  function change(update: (value: T) => T) {
    setValue((value) => (value === undefined ? value : update(value)));
    load();
  }

  return { value, error, load, change };
}
