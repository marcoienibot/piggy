import { act, cleanup, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { OfflineContext } from "./offline";
import { useLoaded } from "./useLoaded";

const get = vi.fn<() => Promise<string>>();
let offline: boolean;

const wrapper = ({ children }: { children: ReactNode }) => (
  <OfflineContext value={offline}>{children}</OfflineContext>
);

const open = (version?: string) =>
  renderHook(({ version }: { version?: string }) => useLoaded(get, version), {
    wrapper,
    initialProps: { version },
  });

beforeEach(() => {
  offline = false;
  get.mockReset();
});
afterEach(cleanup);

test("loads again as soon as Piggy can be reached", async () => {
  offline = true;
  get.mockRejectedValue(new Error("Cannot reach Piggy."));
  const { result, rerender } = open("");
  await vi.waitFor(() => expect(result.current.error).toBe("Cannot reach Piggy."));
  rerender({ version: "" });
  expect(get).toHaveBeenCalledTimes(1);

  get.mockResolvedValue("one");
  offline = false;
  rerender({ version: "" });
  await vi.waitFor(() => expect(result.current.value).toBe("one"));
  expect(result.current.error).toBe("");
});

test("what is there stays while Piggy cannot be reached", async () => {
  get.mockResolvedValue("one");
  const { result, rerender } = open("");
  await vi.waitFor(() => expect(result.current.value).toBe("one"));
  offline = true;
  rerender({ version: "" });
  expect([result.current.value, result.current.error]).toEqual(["one", ""]);
  expect(get).toHaveBeenCalledTimes(1);
});

test("loads again when the version changes, and not before it is known", async () => {
  get.mockResolvedValueOnce("one").mockResolvedValueOnce("two");
  const { result, rerender } = open();
  expect(get).not.toHaveBeenCalled();
  rerender({ version: "1" });
  await vi.waitFor(() => expect(result.current.value).toBe("one"));
  rerender({ version: "2" });
  await vi.waitFor(() => expect(result.current.value).toBe("two"));
});

test("an old answer does not undo a change", async () => {
  let answer = (_: string) => {};
  get.mockResolvedValueOnce("one").mockImplementationOnce(() => new Promise((r) => (answer = r)));
  const { result, rerender } = open("");
  await vi.waitFor(() => expect(result.current.value).toBe("one"));
  rerender({ version: "1" });
  get.mockResolvedValue("changed");
  act(() => result.current.change(() => "changed"));
  await act(async () => answer("one"));
  expect(result.current.value).toBe("changed");
});
