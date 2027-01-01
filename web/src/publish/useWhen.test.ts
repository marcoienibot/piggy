import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import type { Progress } from "./progress";
import { deliveryLike } from "./testing";
import { useWhen } from "./useWhen";

afterEach(() => vi.unstubAllEnvs());

const inSeconds = (time: string) => new Date(time).getTime() / 1000;

/** The hook on a page that shows nothing yet, and what arrives there. */
function open(planned?: number) {
  const nothing: Progress[] = [];
  const { result, rerender } = renderHook((progress) => useWhen(progress, planned), {
    initialProps: nothing,
  });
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
  act(() => now().choose("later"));
  act(() => now().choose("now"));
  // It arrives while the post waits for its turn.
  const { forget } = now();
  arrive(TAKEN_BACK);
  act(() => forget());
  const own = { request: "b", requested_at: 2, due_at: null };
  arrive(TAKEN_BACK, { ...own, state: "waiting" });
  arrive({ ...own, state: "failed" });
  expect(now().choice).toBe("now");

  // What another device does after that counts again.
  arrive({ ...TAKEN_BACK, request: "c", requested_at: 3 });
  expect(now()).toMatchObject({ choice: "later", time: "2099-05-01T08:00" });
});

test("the next free time stays the choice when a post fails, and gives way to a time of its own", () => {
  const { now, arrive } = open();
  act(() => now().choose("next", inSeconds("2020-05-01T08:00")));
  expect(now().agreed).toBe(inSeconds("2020-05-01T08:00"));
  const { forget } = now();
  act(() => forget());
  const own = { request: "b", requested_at: 2 };
  arrive({ ...own, state: "waiting", due_at: inSeconds("2020-05-01T08:00") });
  arrive({ ...own, state: "failed", due_at: inSeconds("2020-05-01T08:00") });
  // Nobody has agreed to another time yet.
  expect(now()).toMatchObject({ choice: "next", agreed: undefined });
  arrive({ ...TAKEN_BACK, request: "c", requested_at: 3 });
  expect(now()).toMatchObject({ choice: "later", time: "2099-05-01T08:00" });
});

test("what the user chooses while a post waits for its turn is for the next one", () => {
  const { now, arrive } = open();
  const { forget } = now();
  act(() => now().choose("later"));
  act(() => now().setTime("2099-07-01T10:00"));
  act(() => forget());
  arrive({ ...TAKEN_BACK, request: "b", state: "failed", due_at: null });
  arrive({ ...TAKEN_BACK, request: "c", requested_at: 3 });
  expect(now()).toMatchObject({ choice: "later", time: "2099-07-01T10:00" });
});

test("a planned time is a choice of the user, until the post has a request", () => {
  const planned = inSeconds("2099-06-01T09:00");
  const { now, arrive } = open(planned);
  expect(now()).toMatchObject({ choice: "later", time: "2099-06-01T09:00" });
  arrive(TAKEN_BACK);
  expect(now()).toMatchObject({ choice: "later", time: "2099-06-01T09:00" });

  // The page is loaded again, and its address still has the planned time.
  const progress = [{ ...deliveryLike(TAKEN_BACK), resolving: false }];
  const { result } = renderHook(() => useWhen(progress, planned));
  expect(result.current).toMatchObject({ choice: "later", time: "2099-05-01T08:00" });
});

test("a planned time is exact until the user types another one", () => {
  vi.stubEnv("TZ", "America/New_York");
  // The clocks show 1:30 twice on that day. This is the second time.
  const planned = Date.parse("2027-11-07T06:30Z") / 1000;
  const { now, arrive } = open(planned);
  const shown = { choice: "later", due: planned, time: "2027-11-07T01:30" };
  expect(now()).toMatchObject(shown);
  act(() => now().choose("now"));
  act(() => now().choose("next", 1));
  // Another device schedules the post for another time, and takes it back.
  arrive(TAKEN_BACK);
  act(() => now().choose("later"));
  expect(now()).toMatchObject(shown);

  act(() => now().setTime("2027-11-07T02:30"));
  act(() => now().choose("now"));
  act(() => now().choose("later"));
  expect(now()).toMatchObject({ choice: "later", due: undefined, time: "2027-11-07T02:30" });
});
