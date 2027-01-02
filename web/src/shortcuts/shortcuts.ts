import { addPost } from "../drafts/addPost";
import { focusOnPublish } from "../publish/focus";
import { focusOnSearch } from "../search/focus";
import { newId } from "../sync/ids";
import { undoNewest } from "../undo";

interface App {
  go: (to: string) => void;
  showList: () => void;
}

interface Shortcut {
  /** As `nameOf` calls them. With a space between two that are pressed one after the other. */
  keys: string;
  /** For the list. */
  label: string;
  /** Returns `false` if the page has nothing for it. */
  run: (app: App) => unknown;
}

/** All of them, for the keyboard and for the list. */
export const SHORTCUTS: Shortcut[] = [
  { keys: "n", label: "New draft", run: ({ go }) => go(`/drafts/${newId()}`) },
  { keys: "/", label: "Search", run: focusOnSearch },
  {
    keys: "Ctrl+Enter",
    label: "Go to “Publish” in a draft, or to the channels if none is chosen",
    run: focusOnPublish,
  },
  {
    keys: "Ctrl+Shift+Enter",
    label: "Add a post to the thread, below the one that you are in",
    run: addPost,
  },
  { keys: "Ctrl+Z", label: "Press the newest “Undo”", run: undoNewest },
  { keys: "g d", label: "Go to Drafts", run: ({ go }) => go("/drafts") },
  { keys: "g s", label: "Go to Scheduled", run: ({ go }) => go("/scheduled") },
  { keys: "g p", label: "Go to Published", run: ({ go }) => go("/published") },
  { keys: "g e", label: "Go to Settings", run: ({ go }) => go("/settings") },
  { keys: "?", label: "Show this list", run: ({ showList }) => showList() },
];

/** A letter of another alphabet, or a mark that is one on a keyboard for Hindi, or the question mark of Arabic. */
const FOREIGN = /^(?!\p{Script=Latin})[\p{L}\p{M}\u061f]$/u;

/**
 * What a key writes, which is where the user finds the letter on a keyboard such as AZERTY. But with a Russian or an Arabic
 * one, for example, it writes none of ours. Then it is what the same key writes on a keyboard of the US.
 */
function keyOf(event: KeyboardEvent) {
  const { key, code, shiftKey } = event;
  // With AltGr, the user wants just that letter.
  if (!FOREIGN.test(key) || event.getModifierState("AltGraph")) {
    return key;
  }
  if (code === "Slash") {
    return shiftKey ? "?" : "/";
  }
  return /^Key([A-Z])$/.exec(code)?.[1] ?? key;
}

/** Leaves out Shift for single keys, because many keyboards need it for "/". Ctrl also stands for the Cmd of a Mac. */
export function nameOf(event: KeyboardEvent) {
  const { ctrlKey, metaKey, shiftKey } = event;
  const key = keyOf(event);
  if (!ctrlKey && !metaKey) {
    return key.toLowerCase();
  }
  // With Ctrl, Shift makes another shortcut of it. A letter itself does not tell, because of Caps Lock.
  return `Ctrl+${shiftKey ? "Shift+" : ""}${key.length > 1 ? key : key.toUpperCase()}`;
}

const OFF = "piggy.shortcuts-off";

/** Whether single keys work, all but those with Ctrl. Programs that type what somebody says can press them by accident. */
export function areOn() {
  return localStorage.getItem(OFF) === null;
}

export function turnOn(isOn: boolean) {
  if (isOn) {
    localStorage.removeItem(OFF);
  } else {
    localStorage.setItem(OFF, "1");
  }
}
