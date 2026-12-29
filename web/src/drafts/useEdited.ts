import { useEffect, useRef, useState } from "react";

interface Stored<T> {
  value: T;
  version: number;
}

/**
 * Something the user edits. Shows what they type at once and stores every change. What is stored can
 * also change elsewhere, in another tab or on another device: that shows up here as soon as it is
 * certain that it does not replace something typed after it.
 */
export function useEdited<T, Extra extends unknown[]>(
  stored: Stored<T>,
  save: (from: T, to: T, ...extra: Extra) => Promise<number>,
) {
  const [value, setValue] = useState(stored.value);
  const [error, setError] = useState("");
  const latest = useRef({
    ...stored,
    saving: 0,
    unsavedFrom: undefined as { value: T } | undefined,
  });

  useEffect(() => {
    const now = latest.current;
    // While a save is running, a newer version is about to arrive.
    if (now.saving === 0 && stored.version > now.version) {
      now.version = stored.version;
      now.value = stored.value;
      setValue(stored.value);
    }
  }, [stored]);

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
      setError("");
    } catch (error) {
      now.unsavedFrom ??= { value: from };
      setError(error instanceof Error ? error.message : String(error));
    }
    now.saving--;
  }

  return { value, edit, error };
}

/** Text that is not even stored in this browser is the one thing Piggy cannot get back. */
export function unsavedMessage(error: string) {
  return `Your last change is not saved, because this browser could not store it. Copy your text before you leave this page. (${error})`;
}
