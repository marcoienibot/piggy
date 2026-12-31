import { act, renderHook } from "@testing-library/react";
import { expect, test } from "vitest";
import type { Progress } from "./progress";
import { deliveryLike } from "./testing";
import { useWhen } from "./useWhen";

const inSeconds = (time: string) => new Date(time).getTime() / 1000;

/** The hook on a page that shows nothing yet, and what arrives there. */
function open() {
  const nothing: Progress[] = [];
  const { result, rerender } = renderHook(useWhen, { initialProps: nothing });
  return {
    now: () => result.current,
    arrive: (...progress: Partial<Progress>[]) =>
      rerender(progress.map((one) => ({ ...deliveryLike({}), resolving: false, ...one }))),
  };
}

const TAKEN_BACK = {
  request: "a",
  state: "canceled",
  requested_at: 1,
  due_at: inSeconds("2099-05-01T08:00"),
} as const;

test("a time from another device does not replace what the user has published with", () => {
  const { now, arrive } = open();
  act(() => now().choose(true));
  act(() => now().choose(false));
  // It arrives while the post waits for its turn.
  const { forget } = now();
  arrive(TAKEN_BACK);
  act(() => forget());
  const own = { request: "b", requested_at: 2, due_at: null };
  arrive(TAKEN_BACK, { ...own, state: "waiting" });
  arrive({ ...own, state: "failed" });
  expect(now().isLater).toBe(false);

  // What another device does after that counts again.
  arrive({ ...TAKEN_BACK, request: "c", requested_at: 3 });
  expect(now()).toMatchObject({ isLater: true, time: "2099-05-01T08:00" });
});

test("what the user chooses while a post waits for its turn is for the next one", () => {
  const { now, arrive } = open();
  const { forget } = now();
  act(() => now().choose(true));
  act(() => now().setTime("2099-07-01T10:00"));
  act(() => forget());
  arrive({ ...TAKEN_BACK, request: "b", state: "failed", due_at: null });
  arrive({ ...TAKEN_BACK, request: "c", requested_at: 3 });
  expect(now()).toMatchObject({ isLater: true, time: "2099-07-01T10:00" });
});
