import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "./App";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "./testing";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

function show(path: string) {
  history.replaceState(null, "", path);
  render(<App />);
}

const link = (name: string) => screen.findByRole("link", { name });
const current = () =>
  [...document.querySelectorAll('a[aria-current="page"]')].map(({ textContent }) => textContent);
const panels = () =>
  [...document.querySelectorAll("main h2")].map(({ textContent }) => textContent).sort();

test("the accounts are apart from the other settings", async () => {
  show("/settings");
  await userEvent.click(await link("General"));
  const general = await screen.findByRole("heading", { level: 1, name: "Settings: General" });
  expect(document.activeElement).toBe(general);
  expect(location.pathname).toBe("/settings/general");
  expect(document.title).toBe("Settings: General · Piggy");
  expect(current()).toEqual(["Settings", "General"]);
  await vi.waitFor(() =>
    expect(panels()).toEqual([
      "AI",
      "AI agents",
      "Address book",
      "Password",
      "Posting times",
      "Session",
      "This browser",
    ]),
  );

  await userEvent.click(await link("Accounts"));
  const accounts = await screen.findByRole("heading", { level: 1, name: "Settings: Accounts" });
  expect(document.activeElement).toBe(accounts);
  expect(location.pathname).toBe("/settings");
  expect(document.title).toBe("Settings: Accounts · Piggy");
  expect(current()).toEqual(["Settings", "Accounts"]);
  expect(panels()).toEqual(["Accounts", "Other networks (optional)"]);
});
