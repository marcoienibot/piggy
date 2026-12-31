/** Presses the newest “Undo” in the notices, and returns whether there is one. */
export function undoNewest() {
  const buttons = document.querySelectorAll<HTMLButtonElement>(".notice .button");
  const newest = [...buttons].at(-1);
  // It is disabled while it is busy. Then this does nothing, and an older one has to wait.
  newest?.click();
  return newest !== undefined;
}
