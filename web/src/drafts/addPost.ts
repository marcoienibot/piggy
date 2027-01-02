/**
 * Presses the button that adds a post below the one with the focus, or at the end if none has it. A thread that is full has
 * no such button. Returns whether the page has a draft to edit.
 */
export function addPost() {
  const focused = document.activeElement?.closest("[data-segment]");
  const button =
    focused?.querySelector<HTMLElement>("[data-add-post]") ??
    document.querySelector<HTMLElement>(".composer > [data-add-post]");
  button?.click();
  return document.querySelector("[data-segment]") !== null;
}
