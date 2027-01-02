import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { channelLike, receive } from "../publish/testing";
import { db, NO_CHANNELS, type Segment, type Variant } from "../sync/db";
import { newId } from "../sync/ids";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import type { Token } from "./api";

const token: Token = {
  id: "1",
  name: "Claude Code",
  created_at: 1_700_000_000,
  last_used_at: null,
};

/** Requests that change something, and the answer to the next one. */
const requests: [string, unknown][] = [];
let answer: () => Response;

function openSettings(tokens: () => Response) {
  fetchMock.mockImplementation(async (path, init) => {
    if (!path.startsWith("/api/tokens")) {
      return path === "/api/connections"
        ? Response.json({ buffer: null, postiz: null })
        : session("signed_in");
    }
    if (init.method === "GET") {
      return tokens();
    }
    requests.push([`${init.method} ${path}`, init.body && JSON.parse(String(init.body))]);
    return answer();
  });
  history.replaceState(null, "", "/settings/general");
  render(<App />);
}

const panel = async () => within(await screen.findByRole("region", { name: "AI agents" }));
type Panel = Awaited<ReturnType<typeof panel>>;
/** The name of the only token. The instructions have headings too. */
const nameOf = async (agents: Panel) =>
  within(await agents.findByRole("listitem")).getByRole("heading").textContent;
const focused = () => document.activeElement?.textContent;

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  requests.length = 0;
});
afterEach(closeBrowser);

test("shows a new token once, with the commands that need it", async () => {
  // It also puts a clipboard into the browser.
  const user = userEvent.setup();
  let tokens: Token[] = [];
  openSettings(() => Response.json(tokens));
  const agents = await panel();
  const name = await agents.findByLabelText("Name of the agent");
  answer = () => Response.json({ error: "There is a token with this name." }, { status: 409 });
  await userEvent.type(name, " Claude Code ");
  await userEvent.click(agents.getByRole("button", { name: "Create token" }));
  await agents.findByText("There is a token with this name.");

  answer = () => Response.json({ ...token, secret: "piggy_123" });
  tokens = [token];
  await userEvent.click(agents.getByRole("button", { name: "Create token" }));
  await agents.findByText("piggy_123");
  expect(requests).toEqual(Array(2).fill(["POST /api/tokens", { name: "Claude Code" }]));
  const header = "Authorization: Bearer piggy_123";
  const url = `${location.origin}/mcp`;
  agents.getByText(
    `claude mcp add --transport http --scope user piggy ${url} --header "${header}"`,
  );
  await user.click(agents.getByRole("button", { name: "Copy: Header" }));
  expect(await navigator.clipboard.readText()).toBe(header);
  await agents.findByText("Copied");

  await userEvent.click(agents.getByRole("button", { name: "Done" }));
  expect(agents.queryByText(/piggy_123/)).toBeNull();
  expect(focused()).toBe("AI agents");
  expect(await nameOf(agents)).toBe("Claude Code");
  agents.getByText(/Never used/);
});

test("revokes a token after asking", async () => {
  let tokens = [{ ...token, last_used_at: 1_700_000_100 }];
  openSettings(() => Response.json(tokens));
  const agents = await panel();
  await agents.findByText(/Last used/);
  // Each button goes away, and the focus has to stay near.
  await userEvent.click(agents.getByRole("button", { name: "Revoke Claude Code" }));
  expect(focused()).toBe("Claude Code");
  await userEvent.click(agents.getByRole("button", { name: "Keep it" }));
  expect(focused()).toBe("Claude Code");
  expect(requests).toEqual([]);

  answer = () => new Response(null, { status: 204 });
  tokens = [];
  await userEvent.click(agents.getByRole("button", { name: "Revoke Claude Code" }));
  await userEvent.click(agents.getByRole("button", { name: "Revoke Claude Code" }));
  await vi.waitFor(() => expect(agents.queryByText(/Last used/)).toBeNull());
  expect(requests).toEqual([["DELETE /api/tokens/1", undefined]]);
  expect(focused()).toBe("AI agents");
});

test("loads the tokens again after an error", async () => {
  let tokens = () => Response.json({ error: "Something went wrong." }, { status: 500 });
  openSettings(() => tokens());
  const agents = await panel();
  await agents.findByText("Something went wrong.");
  tokens = () => Response.json([token]);
  await userEvent.click(agents.getByRole("button", { name: "Try again" }));
  expect(focused()).toBe("AI agents");
  expect(await nameOf(agents)).toBe("Claude Code");
});

test("a draft of an agent says so, and nothing of it is published unseen", async () => {
  fetchMock.mockImplementation(async () => session("signed_in"));
  const segment = (text: string): Segment => ({ id: newId(), text, media_ids: [] });
  const x = await receive("channel", channelLike({}));
  const linkedin = await receive("channel", channelLike({ platform: "linkedin" }));
  const own: Variant = { segments: [segment("For LinkedIn")], settings: {}, reminder: null };
  const post = { ...NO_CHANNELS, segments: [segment("Hello")], copies: [], deleted_at: null };
  const id = await receive("post", {
    ...post,
    origin: "Claude Code",
    channels: [x, linkedin],
    variants: { [linkedin]: own },
  });
  await receive("post", { ...post, segments: [segment("Mine")], origin: null });
  history.replaceState(null, "", "/drafts");
  render(<App />);
  await screen.findByText("Mine");
  expect(screen.getAllByText(/^With /).map((badge) => badge.textContent)).toEqual([
    "With Claude Code",
  ]);
  await userEvent.click(screen.getByText("Hello"));
  await screen.findByText(/worked on this draft/);

  const publish = () => screen.findByRole("button", { name: "Publish now on 2 channels" });
  await userEvent.click(await publish());
  await screen.findByText(/^You have not looked at this/);
  expect(screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Text" }).value).toBe(
    "For LinkedIn",
  );
  expect(await db.outbox.count()).toBe(0);
  await userEvent.click(await publish());
  await vi.waitFor(async () =>
    expect(await db.outbox.toArray()).toMatchObject([{ row: id, change: { type: "publish" } }]),
  );
});
