import { useEffect, useEffectEvent, useState } from "react";

/**
 * Catches files that are dropped anywhere on the page, because the browser would open them and leave Piggy.
 * Returns the post of the thread that gets them if the user lets go now. `parts` are the ids of all posts.
 */
export function useFileDrop(parts: string[], onDrop: (part: string, files: File[]) => void) {
  const [target, setTarget] = useState<string>();

  /** Beside the posts, it is the last one. */
  function partAt({ target }: Event) {
    const part = (target as Element).closest?.<HTMLElement>("[data-segment]")?.dataset.segment;
    return part && parts.includes(part) ? part : parts.at(-1);
  }

  const over = useEffectEvent((event: DragEvent) => {
    if (event.dataTransfer?.types.includes("Files")) {
      event.preventDefault();
      event.dataTransfer.dropEffect = "copy";
      setTarget(partAt(event));
    }
  });
  const drop = useEffectEvent((event: DragEvent) => {
    setTarget(undefined);
    const files = [...(event.dataTransfer?.files ?? [])];
    const part = partAt(event);
    if (files.length > 0 && part) {
      event.preventDefault();
      onDrop(part, files);
    }
  });
  useEffect(() => {
    const gone = new AbortController();
    const { signal } = gone;
    window.addEventListener("dragover", (event) => over(event), { signal });
    window.addEventListener("drop", (event) => drop(event), { signal });
    // Out of the window.
    const leave = ({ relatedTarget }: DragEvent) => relatedTarget ?? setTarget(undefined);
    window.addEventListener("dragleave", leave, { signal });
    return () => gone.abort();
  }, []);

  return target;
}
