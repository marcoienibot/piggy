/** With one of these, a key belongs to the browser or to the system, or does something else in a text. */
export function hasModifier(event: {
  altKey: boolean;
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
}) {
  return event.altKey || event.ctrlKey || event.metaKey || event.shiftKey;
}

/**
 * Brings the control that has the focus into view. A browser does that when it gets the focus, but not when it moves later,
 * and in a line that scrolls it is content with a part of it. Not after a click on a button, because the mouse would miss
 * what moves. For a browser, a text field always has the focus of the keyboard, also after a click.
 */
export function showFocused() {
  const control = document.activeElement;
  // Also a heading or a panel can have the focus, and can be higher than the screen.
  if (
    control instanceof HTMLElement &&
    control.tabIndex >= 0 &&
    control.matches(":focus-visible")
  ) {
    const shown = control.closest("label") ?? control;
    shown.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
}
