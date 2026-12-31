import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { countChanges, inOrder } from "../sync/mutations";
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
    /** What the last save that worked has stored. */
    saved: stored.value,
    saving: 0,
    /** The last save, until it starts, and how many changes there were with it. */
    next: null as { to: T; count: number } | null,
  });

  // A layout effect, so that no key can be pressed before the field shows the new value.
  useLayoutEffect(() => {
    const now = latest.current;
    // While a save is running, a newer version is about to arrive.
    if (now.saving === 0 && now.saved === now.value && stored.version > now.version) {
      now.version = stored.version;
      now.value = stored.value;
      now.saved = stored.value;
      setValue(stored.value);
    }
  }, [stored]);

  useEffect(() => () => setUnsaved(latest.current, null), []);

  function edit(change: (current: T) => T, ...extra: Extra) {
    const now = latest.current;
    const value = change(now.value);
    const isPlain = extra.every((value) => value === undefined);
    // Unless it is another try to store it.
    if (isPlain && value === now.value && value === now.saved) {
      return;
    }
    now.value = value;
    setValue(value);
    if (isPlain && now.next?.count === countChanges()) {
      // A slow device can take longer to store a text than the user to press a key.
      now.next.to = now.value;
      return;
    }
    const next = { to: now.value, count: countChanges() + 1 };
    now.next = next;
    now.saving++;
    inOrder(async () => {
      if (now.next === next) {
        now.next = null;
      }
      let problem: string | null = null;
      try {
        // If the save before this one failed, this one also covers what that did not store.
        const version = await save(now.saved, next.to, ...extra);
        now.saved = next.to;
        now.version = Math.max(now.version, version);
      } catch (error) {
        problem = String(error);
      }
      setUnsaved(now, problem);
      now.saving--;
    });
  }

  return { value, edit };
}
