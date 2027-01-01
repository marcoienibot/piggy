import type { Segment } from "../sync/db";
import type { Obstacle } from "./check";

/** Takes the user to the place where a problem can be solved. */
export function focusOn({ segment = 0, media, setting }: Obstacle, segments: Segment[]) {
  const shown = segments[segment];
  const file = media === undefined ? undefined : shown?.media_ids[media];
  const place =
    (setting && settingAt(setting)) ||
    (file && document.querySelector(`[data-media="${file}"]`)) ||
    (shown && document.querySelector(`[data-segment="${shown.id}"]`));
  const control = place ? controlIn(place) : null;
  control?.focus();
  control?.scrollIntoView({ block: "center" });
}

export function focusOnTab() {
  document.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]')?.focus();
}

/**
 * Takes the user from the text to the panel that publishes it. It only comes with the first channel, so without one, to the
 * channels. Returns whether the page has one of them.
 */
export function focusOnPublish() {
  const panel = document.querySelector(".publish");
  if (!panel) {
    const channel = document.querySelector<HTMLElement>(".picker:not(:has(:checked)) input");
    channel?.focus({ focusVisible: true });
    return channel !== null;
  }
  // Not the button: a key that is pressed twice, or held down, would publish what nobody has looked at.
  // Browsers do not count Ctrl+Enter as a reason to show where the focus is.
  panel.querySelector("h2")?.focus({ focusVisible: true });
  panel.scrollIntoView({ block: "nearest" });
  return true;
}

/** For a button that goes away once it is pressed. What it was about has the focus then, and not the whole page. */
export function focusAround(button: Element) {
  button.closest<HTMLElement>('[tabindex="-1"]')?.focus();
}

/** For a button that goes away together with what it was about. */
export function focusOnHeading() {
  document.querySelector<HTMLElement>("h1")?.focus();
}

/** What belongs to a setting can be missing in the form, for example the title of a list that is empty. */
function settingAt(path: string): Element | null {
  const place = document.querySelector(`[data-setting="${path}"]`);
  const parent = path.split(".").slice(0, -1).join(".");
  return place ?? (parent ? settingAt(parent) : document.querySelector(".settings"));
}

function controlIn(place: Element) {
  const controls = "input:not([hidden]), select, textarea, button:not(:disabled)";
  // A post, an image and a video start with the buttons that move them. A video has no text: it can only be removed.
  return (
    place.querySelector<HTMLElement>("textarea") ??
    place.querySelector<HTMLElement>("[data-media] .item-buttons > :last-child") ??
    place.querySelector<HTMLElement>(controls)
  );
}
