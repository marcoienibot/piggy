/**
 * Takes the user to a post of the thread, an image or a video. Call it before a button goes away that has the
 * focus: without it, the keyboard would start at the top of the page again.
 */
export function focusOnPart(id: string | undefined) {
  document
    .querySelector<HTMLElement>(`[data-segment="${id}"], [data-media="${id}"]`)
    ?.focus({ preventScroll: true });
}

/** What takes the place of an item that is removed: the next one, or the last one. */
export function neighborOf<T>(items: T[], index: number): T | undefined {
  return items[index + 1] ?? items[index - 1];
}
