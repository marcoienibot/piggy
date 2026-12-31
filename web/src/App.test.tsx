import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { Table } from "dexie";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { db } from "./sync/db";
import { newId } from "./sync/ids";
import { savePost } from "./sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "./testing";

beforeEach(openBrowser);
afterEach(closeBrowser);

const refusal = (status: number, error: string) => Response.json({ error }, { status });
const done = () => new Response(null, { status: 204 });
const offline = () => Promise.reject(new TypeError("Failed to fetch"));

function lastRequest() {
  const [path, init] = fetchMock.mock.lastCall ?? [];
  return { path, method: init?.method, body: init?.body && JSON.parse(String(init.body)) };
}

const heading = (name: string) => screen.findByRole("heading", { level: 1, name });

test("sets up a new instance and opens the app", async () => {
  fetchMock.mockResolvedValueOnce(session("setup")).mockResolvedValueOnce(done());
  render(<App />);
  await userEvent.type(await screen.findByLabelText("Setup code"), " abcd-1234 ");
  await userEvent.type(screen.getByLabelText("Choose a password"), "correct horse battery");
  await userEvent.click(screen.getByRole("button", { name: "Set up" }));

  await heading("Drafts");
  expect(lastRequest()).toEqual({
    path: "/api/setup",
    method: "POST",
    body: { code: "abcd-1234", password: "correct horse battery" },
  });
});

test("goes to sign-in when someone else finished the setup first", async () => {
  fetchMock
    .mockResolvedValueOnce(session("setup"))
    .mockResolvedValueOnce(refusal(409, "Piggy is already set up."))
    .mockResolvedValueOnce(session("signed_out"));
  render(<App />);
  await userEvent.type(await screen.findByLabelText("Setup code"), "abcd");
  await userEvent.type(screen.getByLabelText("Choose a password"), "correct horse battery{Enter}");

  await heading("Sign in");
});

test("explains a refused sign-in, then signs in", async () => {
  fetchMock
    .mockResolvedValueOnce(session("signed_out"))
    .mockResolvedValueOnce(refusal(401, "Wrong password."))
    .mockResolvedValueOnce(done());
  render(<App />);
  const password = await screen.findByLabelText("Password");
  await userEvent.type(password, "wrong{Enter}");
  await vi.waitFor(() => expect(screen.getByRole("alert").textContent).toBe("Wrong password."));

  await userEvent.type(password, "{Enter}");
  await heading("Drafts");
  expect(localStorage.getItem("piggy.signed-in")).toBe("1");
});

test("signs in when the browser storage is full", async () => {
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("Full", "QuotaExceededError");
  });
  fetchMock.mockResolvedValueOnce(session("signed_out")).mockResolvedValueOnce(done());
  render(<App />);
  await userEvent.type(await screen.findByLabelText("Password"), "secret{Enter}");
  await heading("Drafts");
});

test("does not mistake a proxy page for a successful sign-in", async () => {
  fetchMock
    .mockResolvedValueOnce(session("signed_out"))
    .mockResolvedValueOnce(new Response("<p>Welcome to the hotel Wi-Fi</p>"));
  render(<App />);
  await userEvent.type(await screen.findByLabelText("Password"), "secret{Enter}");

  await vi.waitFor(() =>
    expect(screen.getByRole("alert").textContent).toMatch(/^Cannot reach Piggy/),
  );
});

test.each([
  ["no network", offline],
  ["a proxy error page", async () => new Response("<h1>Bad gateway</h1>", { status: 502 })],
  ["a server error", async () => refusal(500, "Something went wrong.")],
  ["a captive portal", async () => new Response("<p>Welcome to the hotel Wi-Fi</p>")],
])("keeps the app open with %s", async (_, answer) => {
  rememberSignedIn();
  fetchMock.mockImplementation(answer);
  render(<App />);

  await screen.findByText(/^Offline:/);
  await heading("Drafts");
  expect(localStorage.getItem("piggy.signed-in")).toBe("1");
});

test("ends the session when the server says so", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_out"));
  render(<App />);

  await heading("Sign in");
  expect(localStorage.getItem("piggy.signed-in")).toBeNull();
});

test("without a server, a signed-out browser can retry", async () => {
  fetchMock.mockImplementationOnce(offline);
  render(<App />);
  await heading("Cannot reach Piggy");

  fetchMock.mockImplementationOnce(offline);
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await screen.findByText("Still no answer.");

  fetchMock.mockResolvedValueOnce(session("signed_out"));
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await heading("Sign in");
});

test("notices that the connection is back", async () => {
  rememberSignedIn();
  fetchMock.mockImplementationOnce(offline).mockResolvedValue(session("signed_in"));
  render(<App />);
  await screen.findByText(/^Offline:/);

  window.dispatchEvent(new Event("online"));
  await vi.waitFor(() => expect(screen.queryByText(/^Offline:/)).toBeNull());
});

test("signing in wins over a check that started earlier", async () => {
  let answerLate = (_: Response) => {};
  fetchMock
    .mockResolvedValueOnce(session("signed_out"))
    .mockReturnValueOnce(new Promise((resolve) => (answerLate = resolve)))
    .mockResolvedValueOnce(done());
  render(<App />);
  const password = await screen.findByLabelText("Password");
  window.dispatchEvent(new Event("online"));
  await userEvent.type(password, "secret{Enter}");
  await heading("Drafts");

  await act(async () => answerLate(session("signed_out")));
  await heading("Drafts");
});

test("signs out", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  expect(screen.getByRole("link", { name: "Settings" }).getAttribute("aria-current")).toBe("page");

  fetchMock.mockResolvedValue(done());
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await heading("Sign in");
  expect(lastRequest()).toMatchObject({ path: "/api/session", method: "DELETE" });
});

test("warns before signing out with changes that only this browser has", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  await savePost(db, newId(), [], [{ id: newId(), text: "Precious", media_ids: [] }]);
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  const scroll = vi.spyOn(Element.prototype, "scrollIntoView");
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await screen.findByText(/^1 change is not saved on the server/);
  // The warning is above the button, which can be out of sight then.
  const again = screen.getByRole("button", { name: "Sign out and delete them" });
  expect(document.activeElement).toBe(again);
  expect(scroll.mock.contexts.at(-1)).toBe(again);
  await userEvent.click(screen.getByRole("button", { name: "Stay signed in" }));
  // The button is gone, and the focus has to stay near.
  expect(document.activeElement?.textContent).toBe("Session");
  expect(await db.rows.count()).toBe(1);

  fetchMock.mockResolvedValue(done());
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await userEvent.click(await screen.findByRole("button", { name: "Sign out and delete them" }));
  await heading("Sign in");
  expect(await db.rows.count()).toBe(0);
  expect(await db.outbox.count()).toBe(0);
});

test("changes the password", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(document.activeElement?.textContent).toBe("Password");
  const current = screen.getByLabelText("Current password");
  const fields = [...(current.closest("form")?.querySelectorAll("input") ?? [])];
  // What password managers look for.
  expect(fields.map(({ autocomplete }) => autocomplete)).toEqual([
    "username",
    "current-password",
    "new-password",
  ]);
  await userEvent.type(current, "wrong");
  await userEvent.type(screen.getByLabelText("New password"), "correct horse battery");
  fetchMock.mockImplementation(async () => refusal(422, "The current password is wrong."));
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  await screen.findByText("The current password is wrong.");

  await userEvent.clear(current);
  fetchMock.mockImplementation(offline);
  await userEvent.type(current, "old horse battery{Enter}");
  await screen.findByText(
    "Piggy did not answer, so the password may have changed already. Check your connection and try again.",
  );

  let finish = (_: Response) => {};
  fetchMock.mockImplementation(() => new Promise((resolve) => (finish = resolve)));
  await userEvent.type(current, "{Enter}");
  const cancel = screen.getByRole<HTMLButtonElement>("button", { name: "Cancel" });
  expect([cancel.disabled, ...fields.map(({ readOnly }) => readOnly)]).not.toContain(false);
  expect(document.activeElement).toBe(current);
  finish(done());
  await screen.findByText(/^The password is changed/);
  expect(lastRequest()).toEqual({
    path: "/api/password",
    method: "PUT",
    body: { current: "old horse battery", new: "correct horse battery" },
  });
  expect(screen.queryByLabelText("Current password")).toBeNull();
  expect(document.activeElement?.textContent).toBe("Password");
});

test("warns before signing out with a change that the server refused", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  const change = { id: newId(), type: "upload" as const, name: "pig.png" };
  await db.failures.add({ id: change.id, error: "Not an image.", change });
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await screen.findByText(/^1 change is not saved on the server/);
});

test("signing out keeps what another tab wrote in the meantime", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  fetchMock.mockImplementation(async (_, { method }) => {
    if (method === "DELETE") {
      await savePost(db, newId(), [], [{ id: newId(), text: "Precious", media_ids: [] }]);
    }
    return done();
  });
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await heading("Sign in");
  await screen.findByText(/^You are signed out, but this browser still has your drafts/);
  await screen.findByText(/^1 change is still waiting in this browser/);
  expect(await db.rows.count()).toBe(1);
});

test("leaves the app even if the drafts cannot be deleted", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  fetchMock.mockResolvedValue(done());
  vi.spyOn(db.tables[0] as Table, "clear").mockRejectedValueOnce(new Error("Disk error"));
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await heading("Sign in");
  await screen.findByText(/^You are signed out, but this browser did not delete.*Disk error/);
  expect(localStorage.getItem("piggy.signed-in")).toBeNull();
});

test("says on the sign-in page that changes are waiting", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_out"));
  await savePost(db, newId(), [], [{ id: newId(), text: "Precious", media_ids: [] }]);
  render(<App />);
  await heading("Sign in");
  await screen.findByText(/^1 change is still waiting in this browser/);
  expect(await db.outbox.count()).toBe(1);
});

test("does not pretend to sign out while offline", async () => {
  rememberSignedIn();
  fetchMock.mockImplementation(offline);
  render(<App />);
  await userEvent.click(await screen.findByRole("link", { name: "Settings" }));
  await savePost(db, newId(), [], [{ id: newId(), text: "Precious", media_ids: [] }]);
  await userEvent.click(screen.getByRole("button", { name: "Sign out" }));
  await userEvent.click(await screen.findByRole("button", { name: "Sign out and delete them" }));

  await screen.findByText(/^You are still signed in/);
  expect(await db.rows.count()).toBe(1);
  expect(localStorage.getItem("piggy.signed-in")).toBe("1");
});

test("follows a sign-out in another tab", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await heading("Drafts");

  fetchMock.mockResolvedValue(session("signed_out"));
  window.dispatchEvent(new StorageEvent("storage", { key: "piggy.signed-in" }));
  await heading("Sign in");
});

test("checks the session when the app becomes visible again", async () => {
  rememberSignedIn();
  fetchMock.mockResolvedValue(session("signed_in"));
  render(<App />);
  await heading("Drafts");

  fetchMock.mockResolvedValue(session("signed_out"));
  document.dispatchEvent(new Event("visibilitychange"));
  await heading("Sign in");
});

test("keeps trying while the server cannot be reached", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  try {
    fetchMock.mockImplementationOnce(offline).mockResolvedValue(session("signed_out"));
    render(<App />);
    await heading("Cannot reach Piggy");

    await vi.waitFor(() => {
      vi.advanceTimersByTime(30_000);
      screen.getByRole("heading", { name: "Sign in" });
    });
  } finally {
    vi.useRealTimers();
  }
});
