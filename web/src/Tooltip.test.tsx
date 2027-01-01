import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { IconButton } from "./IconButton";
import { Tooltip } from "./Tooltip";
import { closeBrowser, openBrowser } from "./testing";

beforeEach(() => {
  openBrowser();
  vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
});
afterEach(async () => {
  vi.useRealTimers();
  await closeBrowser();
});

function Page({ hasTrash = true }) {
  return (
    <>
      <p>Text</p>
      {hasTrash && <IconButton icon="" label="Delete" />}
      <IconButton icon="" label="Close" />
      <Tooltip />
    </>
  );
}

/** What can be read now. */
function shown() {
  const tooltip = document.querySelector<HTMLElement>(".tooltip");
  return tooltip?.style.display ? tooltip.textContent : undefined;
}

const button = (name: string) => screen.getByRole("button", { name });
const moveTo = (element: Element, pointerType = "mouse") =>
  fireEvent.pointerMove(element, { pointerType, clientX: 5, clientY: 5 });
const wait = (ms: number) => act(() => vi.advanceTimersByTime(ms));

test("the name of an icon button shows when the mouse stays on it", () => {
  render(<Page />);
  moveTo(button("Delete"));
  wait(400);
  expect(shown()).toBeUndefined();
  // Another button starts anew.
  moveTo(button("Close"));
  wait(400);
  expect(shown()).toBeUndefined();
  wait(100);
  expect(shown()).toBe("Close");
  moveTo(screen.getByText("Text"));
  expect(shown()).toBeUndefined();
});

test("a tooltip stays while the mouse is on it, until it comes to another button", () => {
  render(<Page />);
  moveTo(button("Close"));
  wait(500);
  const tooltip = document.querySelector(".tooltip") as Element;
  // The mouse is on its edge.
  tooltip.getBoundingClientRect = () => new DOMRect(0, 5, 10, 10);
  moveTo(screen.getByText("Text"));
  expect(shown()).toBe("Close");
  // It covers the next button.
  moveTo(button("Delete"));
  expect(shown()).toBeUndefined();
  wait(500);
  expect(shown()).toBe("Delete");
});

test("a tooltip shows with the focus, and a key hides it", () => {
  render(<Page />);
  act(() => button("Delete").focus());
  expect(shown()).toBe("Delete");
  // The mouse is somewhere else.
  moveTo(screen.getByText("Text"));
  expect(shown()).toBe("Delete");
  fireEvent.keyDown(button("Delete"), { key: "Escape" });
  expect(shown()).toBeUndefined();
  act(() => button("Close").focus());
  expect(shown()).toBe("Close");
  act(() => button("Close").blur());
  expect(shown()).toBeUndefined();
});

test.each(["pointerDown", "wheel"] as const)("%s hides a tooltip, also before it shows", (type) => {
  render(<Page />);
  for (const ms of [499, 500]) {
    moveTo(button("Close"));
    wait(ms);
    fireEvent[type](button("Close"));
    wait(500);
    expect(shown()).toBeUndefined();
    moveTo(screen.getByText("Text"));
  }
});

test("a finger shows no tooltip", () => {
  render(<Page />);
  moveTo(button("Close"), "touch");
  wait(500);
  expect(shown()).toBeUndefined();
});

test("a tooltip goes away together with its button", async () => {
  const { rerender } = render(<Page />);
  moveTo(button("Delete"));
  wait(500);
  expect(shown()).toBe("Delete");
  rerender(<Page hasTrash={false} />);
  await act(async () => {});
  expect(shown()).toBeUndefined();
});
