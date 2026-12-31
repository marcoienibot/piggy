import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { changeField, isChanging, movedCursor } from "./changeField";

let field: HTMLTextAreaElement;
let button: HTMLButtonElement;
const execCommand = vi.fn();

beforeEach(() => {
  document.body.innerHTML = "<textarea></textarea><button></button>";
  [field, button] = document.body.children as unknown as [HTMLTextAreaElement, HTMLButtonElement];
  // Like that of a browser. jsdom has none.
  execCommand.mockReset();
  execCommand.mockImplementation((command: string, _: boolean, text: string) => {
    if (document.activeElement === field) {
      const room = field.maxLength < 0 ? undefined : field.maxLength - field.value.length;
      const added = command === "delete" ? "" : text.slice(0, room);
      field.setRangeText(added, field.selectionStart, field.selectionEnd, "end");
      field.dispatchEvent(new InputEvent("input", { bubbles: true }));
    }
  });
  Object.assign(document, { execCommand });
});
afterEach(() => {
  Reflect.deleteProperty(document, "execCommand");
});

test.each([
  ["one word", "Fix teh post", "Fix the post", "insertText", "the"],
  ["words at the end", "Hello", "Hello big world", "insertText", " big world"],
  ["removed words", "Hello big world", "Hello world", "delete", ""],
  // Both start with the same half.
  ["an emoji", "Hi \u{1f600} you", "Hi \u{1f601} you", "insertText", "\u{1f601}"],
])("a script changes %s like the user would", (_, before, after, command, text) => {
  field.value = before;
  button.focus();
  const seen: boolean[] = [];
  field.addEventListener("input", () => seen.push(isChanging(field)));
  changeField(field, after);
  expect(field.value).toBe(after);
  expect(execCommand.mock.calls).toEqual([[command, false, text]]);
  // Whoever changes it stores it too.
  expect(seen).toEqual([true]);
  expect(isChanging(field)).toBe(false);
  expect(document.activeElement).toBe(button);
  expect(field.inputMode).toBeFalsy();
});

test("the cursor stays where the user writes", () => {
  field.value = "Fix teh post";
  field.focus();
  field.setSelectionRange(12, 12);
  changeField(field, "Please fix the post");
  expect(field.selectionStart).toBe(19);
  expect(document.activeElement).toBe(field);
});

test("a script can write more than the user", () => {
  field.maxLength = 5;
  const typed: string[] = [];
  field.addEventListener("input", () => typed.push(field.value));
  changeField(field, "Too long");
  expect(typed).toEqual(["Too long"]);
  expect(execCommand).toHaveBeenCalledOnce();
  expect(field.maxLength).toBe(5);
});

test("nothing happens if the text is the same", () => {
  field.value = "Hello";
  changeField(field, "Hello");
  expect(execCommand).not.toHaveBeenCalled();
});

test.each([
  ["before the change", "one two", "one three", 2, 2],
  ["after the change", "one two", "zero two", 5, 6],
  ["after inserted text", "two", "one two", 0, 0],
  ["at the end", "one two", "one two three", 7, 7],
  ["inside removed text", "one two three", "one three", 6, 5],
  ["in the same text", "aaa", "aaa", 2, 2],
])("the cursor stays in place %s", (_, before, after, cursor, expected) => {
  expect(movedCursor(before, after, cursor)).toBe(expected);
});
