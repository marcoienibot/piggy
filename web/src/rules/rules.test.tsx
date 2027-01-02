import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive } from "../publish/testing";
import { db } from "../sync/db";
import { newId } from "../sync/ids";
import { savePost } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";

import { loadRules } from "./useRules";

const load = vi.hoisted(() => vi.fn());
vi.mock("piggy-rules", async (original) => ({ ...(await original<object>()), default: load }));

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

test("the rules can be loaded again, and the focus does not get lost with the button", async () => {
  load.mockRejectedValue(new Error("Failed to fetch"));
  const id = newId();
  await savePost(db, id, [], [{ id: newId(), text: "Hello", media_ids: [] }]);
  await receive("channel", channelLike({}));
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  const again = await screen.findByRole("button", { name: "Try again" });
  await userEvent.click(again);
  await vi.waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  expect(document.activeElement).toBe(again);
  // With a channel, nothing could be published either.
  expect(screen.queryByText(/^Choose a channel/)).toBeNull();

  load.mockResolvedValue(undefined);
  await userEvent.click(again);
  await vi.waitFor(() => expect(again.isConnected).toBe(false));
  expect(document.activeElement).toBe(screen.getByRole("heading", { level: 1 }));
  screen.getByText("Choose a channel to publish this.");

  // The user can go on writing in the meantime.
  load.mockRejectedValueOnce(new Error("Failed to fetch"));
  await act(loadRules);
  let finish = () => {};
  load.mockReturnValueOnce(
    new Promise<void>((resolve) => {
      finish = resolve;
    }),
  );
  await userEvent.click(await screen.findByRole("button", { name: "Try again" }));
  const text = screen.getByRole("textbox", { name: "Text" });
  await userEvent.click(text);
  await act(async () => finish());
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  expect(document.activeElement).toBe(text);
});

test("without the rules, nobody can say which account takes over a post", async () => {
  load.mockRejectedValue(new Error("Failed to fetch"));
  await act(loadRules);
  const channel = await receive("channel", channelLike({}));
  await receive("group", { name: "Bakery", channels: [channel] });
  history.replaceState(null, "", `/drafts/${newId()}`);
  render(<App />);
  const group = await screen.findByRole("button", { name: "Bakery" });
  expect(group).toHaveProperty("disabled", true);
  load.mockResolvedValue(undefined);
  await act(loadRules);
  await vi.waitFor(() => expect(group).toHaveProperty("disabled", false));
});
