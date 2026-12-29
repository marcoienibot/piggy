import { File } from "node:buffer";
import { cleanup } from "@testing-library/react";
import { vi } from "vitest";
import { db } from "./sync/db";

/** Answers what the app asks the server. Sync has tests of its own and waits for an answer until it stops. */
export const fetchMock = vi.fn<(path: string, init: RequestInit) => Promise<Response>>();

/** A signed-out browser at the start page, with what jsdom lacks. */
export function openBrowser() {
  localStorage.clear();
  history.replaceState(null, "", "/");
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
  Object.assign(navigator, {
    locks: { request: (_name: string, _options: object, work: () => unknown) => work() },
  });
}

export async function closeBrowser() {
  cleanup();
  await Promise.all(db.tables.map((table) => table.clear()));
  vi.restoreAllMocks();
}

export function rememberSignedIn() {
  localStorage.setItem("piggy.signed-in", "1");
}

export const session = (state: string) => Response.json({ state });
