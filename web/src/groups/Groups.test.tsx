import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive } from "../publish/testing";
import { db, type Mutation, type WireRow } from "../sync/db";
import { newId } from "../sync/ids";
import { finishPush, takeBatch } from "../sync/outbox";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { loadGroups } from "./groups";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
  history.replaceState(null, "", "/settings");
});
afterEach(closeBrowser);

const MASTODON = channelLike({ service: "direct", platform: "mastodon", handle: "a@example.org" });
const X = channelLike({ name: "The Bakery" });

const heading = { level: 2, name: "Groups" };
const panel = async () => {
  const { parentElement } = await screen.findByRole("heading", heading);
  return within(parentElement as HTMLElement);
};
const button = async (name: string) => (await panel()).findByRole("button", { name });
const field = () => screen.getByLabelText<HTMLInputElement>("Name");
const chips = async () =>
  (await panel())
    .getAllByRole<HTMLInputElement>("checkbox")
    .map(({ checked, labels }) => [labels?.[0]?.textContent, checked]);

async function changes() {
  const entries = await db.outbox.toArray();
  return entries.map(({ change: { id, ...change } }) => change as Mutation);
}

test("groups are added, changed and removed on the page with the accounts", async () => {
  const mastodon = await receive("channel", MASTODON);
  const bakery = await receive("channel", { ...MASTODON, name: "The Bakery" });
  const x = await receive("channel", X);
  render(<App />);
  await userEvent.click(await button("Add group"));
  expect(document.activeElement).toBe(field());
  expect(await chips()).toEqual([
    ["Mastodon Acme", false],
    ["Mastodon The Bakery", false],
    ["X The Bakery", false],
  ]);
  await userEvent.type(field(), " Bakery ");
  await userEvent.click(screen.getByRole("checkbox", { name: "Mastodon The Bakery" }));
  await userEvent.click(screen.getByRole("checkbox", { name: "X The Bakery" }));
  await userEvent.click(await button("Save"));
  await (await panel()).findByText("Mastodon (The Bakery) and X (The Bakery)");
  expect(document.activeElement).toBe(await button("Add group"));
  const [{ id: group } = { id: "" }] = await loadGroups();
  const added = { type: "save_group", group, is_new: true, name: "Bakery", add: [bakery, x] };
  expect(await changes()).toEqual([{ ...added, remove: [] }]);

  await userEvent.click(await button("Edit Bakery"));
  expect((await chips()).map(([, isChosen]) => isChosen)).toEqual([false, true, true]);
  await userEvent.click(screen.getByRole("checkbox", { name: "Mastodon Acme" }));
  await userEvent.click(screen.getByRole("checkbox", { name: "X The Bakery" }));
  await userEvent.click(await button("Save"));
  await (await panel()).findByText("Mastodon (Acme) and Mastodon (The Bakery)");
  expect(document.activeElement).toBe(await button("Edit Bakery"));
  // Not the name, because another device can have changed it in the meantime.
  expect((await changes()).slice(1)).toEqual([
    { type: "save_group", group, is_new: false, add: [mastodon], remove: [x] },
  ]);
  await userEvent.click(await button("Edit Bakery"));
  await userEvent.click(await button("Save"));
  expect(await changes()).toHaveLength(2);

  await userEvent.click(await button("Remove Bakery"));
  await vi.waitFor(async () => expect(await loadGroups()).toEqual([]));
  expect(document.activeElement).toBe(await button("Add group"));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  await (await panel()).findByText("Mastodon (Acme) and Mastodon (The Bakery)");
  expect((await changes()).slice(2)).toEqual([
    { type: "delete_group", group },
    { type: "save_group", group, name: "Bakery", add: [bakery, mastodon], is_new: true },
  ]);
});

test("there are no groups without an account, and one that is gone comes back to its group", async () => {
  const mastodon = await receive("channel", { ...MASTODON, state: "gone" });
  render(<App />);
  await screen.findByRole("heading", { name: "Accounts" });
  const group = await receive("group", { name: "My own", channels: [mastodon] });
  expect(screen.queryByRole("heading", heading)).toBeNull();

  const x = await receive("channel", X);
  await (await panel()).findByText("No account");
  // The one that is gone stays in the group, and nobody sees it.
  await userEvent.click(await button("Edit My own"));
  expect(await chips()).toEqual([["X The Bakery", false]]);
  await userEvent.click(screen.getByRole("checkbox", { name: "X The Bakery" }));
  await userEvent.click(await button("Save"));
  await (await panel()).findByText("X (The Bakery)");
  expect(await changes()).toEqual([
    { type: "save_group", group, is_new: false, add: [x], remove: [] },
  ]);
  await receive("channel", { ...MASTODON, state: "reconnect" }, mastodon);
  await (await panel()).findByText("Mastodon (Acme) and X (The Bakery)");
});

test("a group needs an account, and a name that no other group has", async () => {
  await receive("channel", X);
  await receive("group", { name: "Café", channels: [] });
  render(<App />);
  await userEvent.click(await button("Add group"));
  await userEvent.type(field(), " {Enter}");
  await screen.findByText("Write a name.");
  await userEvent.type(field(), "CAFÉ{Enter}");
  await screen.findByText("There is already a group called “CAFÉ”.");
  expect(document.activeElement).toBe(field());
  await userEvent.type(field(), " 2{Enter}");
  await screen.findByText("Choose at least one account.");
  expect(document.activeElement).toBe(screen.getByRole("checkbox"));
  expect(await changes()).toEqual([]);
  await userEvent.keyboard(" {Enter}");
  await button("Edit CAFÉ 2");

  // Another device can have added one with this name before.
  const [change] = await takeBatch(db, 1);
  const error = "There is already a group called “CAFÉ 2”.";
  const [{ id } = { id: "" }] = (await loadGroups()).filter(({ name }) => name === "CAFÉ 2");
  const row: WireRow = { entity: "group", id, seq: 1, data: null };
  const results = [{ id: change?.id ?? newId(), error }];
  await act(() => finishPush(db, { results, rows: [row] }));
  await screen.findByText("A group of accounts was not saved");
  screen.getByText(error);
  expect(screen.queryByRole("button", { name: "Edit CAFÉ 2" })).toBeNull();
});

test("two quick presses on “Save” make one group", async () => {
  await receive("channel", X);
  render(<App />);
  await userEvent.click(await button("Add group"));
  await userEvent.type(field(), "Bakery");
  await userEvent.click(screen.getByRole("checkbox"));
  const save = await button("Save");
  fireEvent.click(save);
  fireEvent.click(save);
  await button("Edit Bakery");
  await vi.waitFor(async () => expect(await changes()).toHaveLength(2));
  expect(await loadGroups()).toHaveLength(1);
});
