import { File } from "node:buffer";
import { cleanup } from "@testing-library/react";
import { vi } from "vitest";
import { db, type Media } from "./sync/db";
import { finishPull } from "./sync/outbox";
import { forgetLost } from "./sync/unsaved";

/** Answers what the app asks the server. Sync has tests of its own and waits for an answer until it stops. */
export const fetchMock = vi.fn<(path: string, init: RequestInit) => Promise<Response>>();

/** A signed-out browser at the start page, with what jsdom lacks. */
export function openBrowser() {
  localStorage.clear();
  sessionStorage.clear();
  history.replaceState(null, "", "/");
  // Sync is done, and the server has nothing yet.
  finishPull(db, { since: 0 }, { rows: [], seq: 0 }).catch(console.error);
  fetchMock.mockReset();
  vi.stubGlobal("fetch", (path: string, init: RequestInit) =>
    path.startsWith("/api/sync/")
      ? new Promise((_, reject) => {
          init.signal?.addEventListener("abort", () => reject(init.signal?.reason));
        })
      : fetchMock(path, init),
  );
  // The files of jsdom cannot be stored in the fake IndexedDB.
  vi.stubGlobal("File", File);
  URL.createObjectURL = () => "blob:file";
  URL.revokeObjectURL = () => {};
  Element.prototype.scrollIntoView = () => {};
  vi.stubGlobal("matchMedia", () => ({ matches: false }));
  // Without them, a popover is always hidden.
  HTMLElement.prototype.showPopover = function () {
    this.style.display = "block";
  };
  HTMLElement.prototype.hidePopover = function () {
    this.style.display = "";
  };
  // Every open dialog of the app is a modal one.
  Object.assign(HTMLDialogElement.prototype, {
    matches(selectors: string) {
      return Element.prototype.matches.call(this, selectors === ":modal" ? "[open]" : selectors);
    },
  });
  let before: Element | null;
  HTMLDialogElement.prototype.showModal = function () {
    if (this.open) {
      throw new DOMException("It is already open.", "InvalidStateError");
    }
    before = document.activeElement;
    this.open = true;
  };
  HTMLDialogElement.prototype.close = function () {
    if (this.open) {
      this.open = false;
      (before as HTMLElement).focus();
      this.dispatchEvent(new Event("close"));
    }
  };
  vi.stubGlobal(
    "ResizeObserver",
    // Says the first size, like that of a browser.
    class {
      disconnect = () => {};
      observe: () => void;
      constructor(onResize: () => void) {
        this.observe = onResize;
      }
    },
  );
  Object.assign(navigator, {
    // Options can come before the work.
    locks: { request: (_name: string, ...rest: unknown[]) => (rest.at(-1) as () => unknown)() },
  });
}

export async function closeBrowser() {
  cleanup();
  forgetLost();
  await Promise.all(db.tables.map((table) => table.clear()));
  vi.restoreAllMocks();
}

export function rememberSignedIn() {
  localStorage.setItem("piggy.signed-in", "1");
}

export const session = (state: string) => Response.json({ state });

/** An image as the server knows it. */
export function storedImage(alt_text = "", alt_source: Media["alt_source"] = "user"): Media {
  return {
    mime: "image/png",
    size: 5,
    width: 1,
    height: 1,
    alt_text,
    alt_source: alt_text ? alt_source : "none",
    alt_problem: null,
  };
}
