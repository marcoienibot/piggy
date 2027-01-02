import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, deliveryLike, receive } from "../publish/testing";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";

const LINKEDIN = channelLike({
  service: "direct",
  platform: "linkedin",
  name: "Bakery",
  handle: null,
  reminders: "always",
});

/** Requests that change something, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response;

async function openSettings() {
  history.replaceState(null, "", "/settings");
  render(<App />);
  return within(await screen.findByRole("region", { name: "By hand" }));
}

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  requests.length = 0;
  fetchMock.mockImplementation(async (path, init) => {
    switch (path) {
      case "/api/connections":
        return Response.json({ buffer: null, postiz: null });
      case "/api/accounts":
        return Response.json([]);
    }
    if (!path.startsWith("/api/channels")) {
      return session("signed_in");
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    return answer();
  });
});
afterEach(closeBrowser);

test("adds a channel on which the user publishes by hand", async () => {
  const manual = await openSettings();
  await userEvent.click(manual.getByRole("button", { name: "Add channel" }));
  expect(document.activeElement?.textContent).toBe("By hand");
  expect(manual.getByRole<HTMLInputElement>("radio", { name: "LinkedIn" }).checked).toBe(true);
  await userEvent.click(manual.getByRole("radio", { name: "X" }));
  answer = () => Response.json({ error: "This name is too long." }, { status: 422 });
  await userEvent.type(manual.getByLabelText("Name of your account or page"), " Bakery ");
  await userEvent.click(manual.getByRole("button", { name: "Add" }));
  await manual.findByText("This name is too long.");

  await userEvent.click(manual.getByRole("radio", { name: "LinkedIn" }));
  answer = () => Response.json({ channel: "1" });
  await userEvent.click(manual.getByRole("button", { name: "Add" }));
  await manual.findByRole("button", { name: "Add channel" });
  expect(document.activeElement?.textContent).toBe("By hand");
  expect(requests).toEqual([
    ["POST /api/channels", { network: "x", name: "Bakery" }],
    ["POST /api/channels", { network: "linkedin", name: "Bakery" }],
  ]);
  // It arrives by sync. Before that, a draft could not offer it.
  expect(manual.queryByText(/^You can choose/)).toBeNull();
  await act(() => receive("channel", LINKEDIN, "1"));
  await manual.findByText(/^You can choose this channel in a draft now\./);
  expect(manual.getByRole("listitem").textContent).toContain("LinkedInBakery · by hand");
});

test("removes a channel after asking", async () => {
  const id = await receive("channel", LINKEDIN);
  await receive("channel", { ...LINKEDIN, name: "Old", state: "gone" });
  await receive("channel", channelLike({ service: "direct", platform: "mastodon" }));
  for (const state of ["pending", "pending", "published"] as const) {
    await receive("delivery", deliveryLike({ channel: id, state }));
  }
  const manual = await openSettings();
  const item = within(await manual.findByRole("listitem", { name: "LinkedIn (Bakery)" }));
  expect(manual.getAllByRole("listitem")).toHaveLength(1);
  const remove = async () => userEvent.click(await item.findByRole("button", { name: /^Remove/ }));
  await remove();
  await item.findByText(/^2 posts wait in Piggy for this channel\./);
  await userEvent.click(item.getByRole("button", { name: "Keep it" }));
  // Each button goes away, and the focus has to stay near.
  expect(document.activeElement?.getAttribute("aria-label")).toBe("LinkedIn (Bakery)");
  expect(requests).toEqual([]);

  await remove();
  answer = () => Response.json({ error: "Something went wrong." }, { status: 500 });
  await remove();
  await item.findByText("Something went wrong.");
  answer = () => new Response(null, { status: 204 });
  await remove();
  await vi.waitFor(() => expect(document.activeElement?.textContent).toBe("By hand"));
  expect(requests).toEqual(Array(2).fill([`DELETE /api/channels/${id}`, undefined]));
  await act(() => receive("channel", { ...LINKEDIN, state: "gone" }, id));
  await vi.waitFor(() => expect(manual.queryByRole("listitem")).toBeNull());
});

test("says that a channel in Buffer can be the same account", async () => {
  await receive("channel", LINKEDIN);
  await receive("channel", channelLike({ platform: "linkedin", name: "Bakery", handle: null }));
  await openSettings();
  const channels = within(await screen.findByRole("region", { name: "Channels in Buffer" }));
  await channels.findByText(
    /^LinkedIn by hand and LinkedIn in Buffer seem to be the same account\./,
  );
});
