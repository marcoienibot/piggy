/** The field that a script changes at the moment. What it says then is not news. */
let changing: HTMLTextAreaElement | null = null;

export function isChanging(field: HTMLTextAreaElement) {
  return field === changing;
}

/** Changes the text of a field as if the user had typed it, so that the undo of the browser knows it. */
export function changeField(field: HTMLTextAreaElement, text: string) {
  const { value: before, selectionStart, selectionEnd } = field;
  if (before === text) {
    return;
  }
  const focused = document.activeElement as HTMLElement | null;
  const isElsewhere = focused !== field;
  changing = field;
  if (isElsewhere) {
    // A phone must not open its keyboard for this.
    field.inputMode = "none";
    field.focus({ preventScroll: true });
  }
  if (!type(field, text)) {
    field.value = text;
  }
  field.setSelectionRange(
    movedCursor(before, text, selectionStart),
    movedCursor(before, text, selectionEnd),
  );
  if (isElsewhere) {
    field.blur();
    focused?.focus({ preventScroll: true });
    field.removeAttribute("inputmode");
  }
  changing = null;
}

/** Replaces only the words that changed. Returns whether that worked. */
function type(field: HTMLTextAreaElement, text: string) {
  // Old, but the only way to do this, and all browsers have it.
  if (!document.execCommand) {
    return false;
  }
  const before = field.value;
  let { start, end } = sameEnds(before, text);
  // A browser does not replace a part of an emoji or of a letter with an accent.
  const isInWord = (at: number) => /^\S\S$/.test(before.slice(Math.max(at - 1, 0), at + 1));
  while (isInWord(start)) {
    start--;
  }
  while (isInWord(before.length - end)) {
    end--;
  }
  const added = text.slice(start, text.length - end);
  field.setSelectionRange(start, before.length - end);
  // It is only for the user.
  const maxLength = field.getAttribute("maxlength");
  field.removeAttribute("maxlength");
  document.execCommand(added ? "insertText" : "delete", false, added);
  if (maxLength !== null) {
    field.setAttribute("maxlength", maxLength);
  }
  return field.value === text;
}

/** How many characters are the same at the start and at the end. */
function sameEnds(before: string, after: string) {
  const shorter = Math.min(before.length, after.length);
  let start = 0;
  while (start < shorter && before[start] === after[start]) {
    start++;
  }
  let end = 0;
  while (end < shorter - start && before.at(-1 - end) === after.at(-1 - end)) {
    end++;
  }
  return { start, end };
}

/** Where the cursor belongs after the text around it changed. */
export function movedCursor(before: string, after: string, cursor: number) {
  const { start, end } = sameEnds(before, after);
  if (cursor <= start) {
    return cursor;
  }
  if (cursor >= before.length - end) {
    return cursor + after.length - before.length;
  }
  return after.length - end;
}
