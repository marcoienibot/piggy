import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { setUnsaved } from "../sync/unsaved";

interface Stored<T> {
  value: T;
  version: number;
}

/**
 * Something the user edits. Shows what they type at once and stores every change. What is stored can
 * also change elsewhere, in another tab or on another device: that shows up here as soon as it is
 * certain that it does not replace something typed after it, or something that could not be stored.
 */
export function useEdited<T, Extra extends unknown[]>(
  stored: Stored<T>,
  save: (from: T, to: T, ...extra: Extra) => Promise<number>,
) {
  const [value, setValue] = useState(stored.value);
  const latest = useRef({
    ...stored,
    saving: 0,
    unsavedFrom: undefined as { value: T } | undefined,
  });

  // A layout effect, so that no key can be pressed before the field shows the new value.
  useLayoutEffect(() => {
    const now = latest.current;
    // While a save is running, a newer version is about to arrive.
    if (now.saving === 0 && !now.unsavedFrom && stored.version > now.version) {
      now.version = stored.version;
      now.value = stored.value;
      setValue(stored.value);
    }
  }, [stored]);

  useEffect(() => () => setUnsaved(latest.current, null), []);

  async function edit(change: (current: T) => T, ...extra: Extra) {
    const now = latest.current;
    // After a failure, the next save also has to cover what the failed one did not store.
    const from = now.unsavedFrom?.value ?? now.value;
    now.unsavedFrom = undefined;
    now.value = change(now.value);
    setValue(now.value);
    now.saving++;
    try {
      const version = await save(from, now.value, ...extra);
      now.version = Math.max(now.version, version);
      now.unsavedFrom = undefined;
      setUnsaved(now, null);
    } catch (error) {
      now.unsavedFrom ??= { value: from };
      setUnsaved(now, String(error));
    }
    now.saving--;
  }

  return { value, edit };
}
