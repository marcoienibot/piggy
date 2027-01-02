import { act, renderHook } from "@testing-library/react";
import { expect, test, vi } from "vitest";
import { inOrder } from "../sync/mutations";
import { forgetLost, useLost, useUnsaved } from "../sync/unsaved";
import { useEdited } from "./useEdited";

type Save = (from: string, to: string) => Promise<number>;
const open = (value: string, version: number, save: Save, key?: string) =>
  renderHook(({ stored }) => useEdited(stored, save, key), {
    initialProps: { stored: { value, version } },
  });
const allStored = () => act(() => inOrder(async () => {}));

test("an editor goes on with what the one before it has stored, until the page shows it", async () => {
  const save = vi.fn<Save>().mockResolvedValueOnce(2).mockResolvedValueOnce(3);
  const first = open("a", 1, save, "draft");
  act(() => first.result.current.edit(() => "ab"));
  first.unmount();
  await allStored();

  expect(open("a", 1, save, "another draft").result.current.value).toBe("a");
  const second = open("a", 1, save, "draft");
  expect(second.result.current.value).toBe("ab");
  act(() => second.result.current.edit((text) => `${text}c`));
  await allStored();
  expect(save.mock.calls).toEqual([
    ["a", "ab"],
    ["ab", "abc"],
  ]);

  second.rerender({ stored: { value: "abc", version: 3 } });
  second.unmount();
  // Nothing is kept any more, not even for a page that is behind.
  expect(open("a", 1, save, "draft").result.current.value).toBe("a");
});

test("without a key, an editor knows nothing of the one before it", async () => {
  const save = vi.fn<Save>().mockResolvedValue(2);
  const first = open("a", 1, save);
  act(() => first.result.current.edit(() => "ab"));
  first.unmount();
  expect(open("a", 1, save).result.current.value).toBe("a");
  await allStored();
});

test("what could not be stored is lost with its editor, unless another one goes on with it", async () => {
  const { result: lost } = renderHook(() => useLost());
  const { result: unsaved } = renderHook(() => useUnsaved());
  const save = vi.fn<Save>().mockRejectedValue("Quota exceeded");
  const first = open("a", 1, save, "draft");
  act(() => first.result.current.edit(() => "ab"));
  await allStored();
  act(() => first.result.current.edit(() => "abc"));
  first.unmount();
  expect(lost.current).toHaveLength(1);

  // It is not certain yet that the last change cannot be stored either.
  const second = open("a", 1, save, "draft");
  expect(second.result.current.value).toBe("abc");
  expect(lost.current).toEqual([]);
  expect(unsaved.current).toBe("Quota exceeded");
  await allStored();
  second.unmount();
  expect(lost.current).toHaveLength(1);

  expect(open("a", 1, save, "draft").result.current.value).toBe("a");
  expect(lost.current).toHaveLength(1);
  act(() => forgetLost());
  expect(lost.current).toEqual([]);
});

test("a warning that was dismissed comes back with its editor, if that still cannot store the text", async () => {
  const { result: lost } = renderHook(() => useLost());
  const { result: unsaved } = renderHook(() => useUnsaved());
  const save = vi.fn<Save>().mockRejectedValue("Quota exceeded");
  const first = open("a", 1, save, "draft");
  act(() => first.result.current.edit(() => "ab"));
  await allStored();
  act(() => first.result.current.edit(() => "abc"));
  first.unmount();
  const known = lost.current;
  expect(known).toHaveLength(1);
  // It waits for the last change, and the user comes back before that.
  inOrder(async () => forgetLost(known));
  const second = open("a", 1, save, "draft");
  await allStored();
  expect(second.result.current.value).toBe("abc");
  expect(unsaved.current).toBe("Quota exceeded");

  second.unmount();
  act(() => forgetLost());
  expect(lost.current).toEqual([]);
});
