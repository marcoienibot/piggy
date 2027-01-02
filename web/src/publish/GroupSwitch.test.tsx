import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { App } from "../App";
import { loadRules } from "../rules/useRules";
import { type Channel, type Delivery, db, NO_CHANNELS, type Settings } from "../sync/db";
import { newId } from "../sync/ids";
import {
  addChannels,
  deleteGroup,
  inOrder,
  savePost,
  saveSettings,
  saveVariant,
} from "../sync/mutations";
import { finishPull, isComplete } from "../sync/outbox";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { channelLike, deliveryLike, receive, storedPost } from "./testing";

beforeEach(async () => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
  await loadRules();
});
afterEach(closeBrowser);

const channel = (platform: string, name: string, more: Partial<Channel> = {}) =>
  receive("channel", channelLike({ service: "direct", platform, name, handle: null, ...more }));

/** The accounts of a person, and those of a bakery. Only the person is on LinkedIn, and only the bakery is on Facebook. */
async function accounts() {
  const own = {
    bluesky: await channel("bluesky", "Alice"),
    linkedin: await channel("linkedin", "Alice"),
    mastodon: await channel("mastodon", "Alice"),
  };
  const bakery = {
    bluesky: await channel("bluesky", "Bakery"),
    facebook: await channel("facebook", "Bakery", { service: "buffer" }),
    mastodon: await channel("mastodon", "Bakery"),
  };
  const groups = {
    bakery: await receive("group", { name: "Bakery", channels: Object.values(bakery) }),
    own: await receive("group", { name: "My own", channels: Object.values(own) }),
  };
  return { own, bakery, groups };
}

/** Stores a draft that is for these channels, and opens it. */
async function open(...channels: (string | [channel: string, Settings])[]) {
  const id = newId();
  if (channels.length > 0) {
    const segments = [{ id: newId(), text: "Fresh bread", media_ids: [] }];
    await savePost(db, id, [], segments);
    await addChannels(
      db,
      id,
      channels.map((one) => (typeof one === "string" ? [one, {}] : one)),
    );
  }
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  await screen.findByRole("textbox", { name: "Text" });
  if (await isComplete(db)) {
    await vi.waitFor(() => expect(document.querySelector(".tab:disabled")).toBeNull());
  }
  return id;
}

const choices = () => screen.queryByRole("group", { name: "Switch the post to another group" });
const choice = (name: string) => within(choices() as HTMLElement).getByRole("button", { name });
const opened = () =>
  within(choices() as HTMLElement)
    .getAllByRole("button", { pressed: true })
    .map(({ textContent }) => textContent)
    .join();
/** Every channel on the page, with "+" if it is chosen. */
const chips = () =>
  screen
    .getAllByRole<HTMLInputElement>("checkbox")
    .map(({ checked, labels }) => `${checked ? "+" : ""}${labels?.[0]?.textContent}`);
const channelsOf = async (id: string) => (await storedPost(id))?.channels;
const again = () => screen.queryByRole("button", { name: /^Same as last time/ })?.textContent;

test("another group takes over the post, and nothing else of it changes", async () => {
  const { own, bakery } = await accounts();
  const id = await open(own.bluesky, own.linkedin, own.mastodon);
  const ownText = [{ id: newId(), text: "Bread!", media_ids: [] }];
  await act(() => saveVariant(db, id, own.mastodon, null, ownText));
  expect(opened()).toBe("My own");
  expect(chips()).toEqual(["+Bluesky Alice", "+LinkedIn Alice", "+Mastodon Alice"]);

  await userEvent.click(choice("Bakery"));
  await screen.findByText(
    "Chosen: Bluesky (Bakery) and Mastodon (Bakery). Taken out: Bluesky (Alice) and Mastodon (Alice).",
  );
  const loss = screen.getByText("Taken out without a replacement: LinkedIn (Alice).");
  expect(loss.className).toBe("warning");
  await vi.waitFor(() =>
    expect(chips()).toEqual(["+Bluesky Bakery", "Facebook Bakery", "+Mastodon Bakery"]),
  );
  expect(opened()).toBe("Bakery");
  expect(document.activeElement).toBe(choice("Bakery"));
  expect(await storedPost(id)).toMatchObject({
    channels: [bakery.bluesky, bakery.mastodon],
    segments: [{ text: "Fresh bread" }],
    variants: { [own.mastodon]: { segments: [{ text: "Bread!" }] } },
  });

  // All accounts are only shown.
  await userEvent.click(choice("All accounts"));
  await vi.waitFor(() => expect(chips()).toHaveLength(6));
  expect(screen.queryByText(/Taken out: /)).toBeNull();
  expect(await channelsOf(id)).toEqual([bakery.bluesky, bakery.mastodon]);

  // A channel that comes back has its own text again.
  await userEvent.click(choice("My own"));
  await vi.waitFor(async () => expect(await channelsOf(id)).toEqual([own.bluesky, own.mastodon]));
  await screen.findByText(/^Own text/);
  await screen.findByText(/^Chosen: /);
  expect(screen.queryByText(/without a replacement|settings moved/)).toBeNull();
});

test("quick presses end with the last group", async () => {
  const { own, bakery, groups } = await accounts();
  const cafe = await channel("mastodon", "Café");
  await receive("group", { name: "Café", channels: [cafe, own.linkedin] });
  const id = await open(own.bluesky, own.linkedin, own.mastodon);
  // The page does not get to show any of them in between.
  for (const name of ["Bakery", "My own", "Bakery", "Café"]) {
    fireEvent.click(choice(name));
  }
  await vi.waitFor(() => expect(chips()).toEqual(["LinkedIn Alice", "+Mastodon Café"]));
  expect(await channelsOf(id)).toEqual([cafe]);
  expect(opened()).toBe("Café");

  fireEvent.click(choice("Bakery"));
  fireEvent.click(choice("All accounts"));
  await vi.waitFor(async () => expect(await channelsOf(id)).toEqual([bakery.mastodon]));
  expect(opened()).toBe("All accounts");
  cleanup();

  // The next draft opens with the last group, until that one is removed.
  await open();
  expect(opened()).toBe("All accounts");
  await userEvent.click(choice("Bakery"));
  cleanup();
  await open();
  expect(opened()).toBe("Bakery");
  await act(() => deleteGroup(db, groups.bakery));
  await vi.waitFor(() => expect(opened()).toBe("All accounts"));
  cleanup();
  await open();
  expect(opened()).toBe("All accounts");
});

test("a draft opens with a group that has all its channels", async () => {
  const { own, bakery, groups } = await accounts();
  const all = Object.values(bakery);
  await receive("group", { name: "Both", channels: [...all, own.mastodon] });
  const cases: [last: string | null, channels: string[], opened: string][] = [
    [null, [], "All accounts"],
    [groups.own, [], "My own"],
    [groups.own, [own.mastodon], "My own"],
    [null, [own.mastodon], "Both"],
    [groups.bakery, [bakery.bluesky], "Bakery"],
    [groups.own, [bakery.bluesky], "Bakery"],
    [groups.own, [bakery.bluesky, own.mastodon], "Both"],
    [groups.own, [bakery.bluesky, own.linkedin], "All accounts"],
    [newId(), [], "All accounts"],
  ];
  for (const [last, channels, expected] of cases) {
    localStorage.clear();
    rememberSignedIn();
    if (last) {
      localStorage.setItem("piggy.group", last);
    }
    await open(...channels);
    expect(opened()).toBe(expected);
    cleanup();
  }
});

/** The browser has everything from the server now. */
const finishLoading = () => act(() => finishPull(db, { since: 0 }, { rows: [], seq: 0 }));

test("a post only moves once this browser has every account", async () => {
  await db.meta.clear();
  const { own, bakery } = await accounts();
  const shop = newId();
  await receive("group", { name: "Twins", channels: [bakery.mastodon, shop] });
  const unknown = newId();
  const id = await open(own.mastodon, unknown);
  for (const name of ["Twins", "Bakery", "All accounts"]) {
    expect(choice(name)).toHaveProperty("disabled", true);
    fireEvent.click(choice(name));
  }
  expect(await channelsOf(id)).toEqual([own.mastodon, unknown]);
  expect(opened()).toBe("All accounts");

  await act(() =>
    receive(
      "channel",
      channelLike({ service: "direct", platform: "mastodon", name: "Shop" }),
      shop,
    ),
  );
  await finishLoading();
  await vi.waitFor(() => expect(choice("Twins")).toHaveProperty("disabled", false));
  await userEvent.click(choice("Twins"));
  await screen.findByText("Taken out without a replacement: Mastodon (Alice).");
  // One that the browser still does not know is not its to take out.
  expect(await channelsOf(id)).toEqual([unknown]);
});

test("a browser that is still loading everything opens the group once it is there", async () => {
  await db.meta.clear();
  await open();
  const { own, bakery, groups } = await accounts();
  await screen.findByRole("button", { name: "My own" });
  expect(opened()).toBe("All accounts");
  // The user has decided something, so the page stays as it is.
  await userEvent.click(screen.getByRole("checkbox", { name: "LinkedIn Alice" }));
  await vi.waitFor(() => expect(chips()).toContain("+LinkedIn Alice"));
  expect(opened()).toBe("All accounts");
  cleanup();

  const id = newId();
  history.replaceState(null, "", `/drafts/${id}`);
  render(<App />);
  await vi.waitFor(() => expect(opened()).toBe("All accounts"));
  const data = { ...NO_CHANNELS, segments: [], copies: [], deleted_at: null };
  await act(() => receive("post", { ...data, channels: [own.mastodon] }, id));
  await vi.waitFor(() => expect(opened()).toBe("My own"));
  await act(() => receive("post", { ...data, channels: [bakery.mastodon] }, id));
  await vi.waitFor(() => expect(opened()).toBe("Bakery"));

  // From now on, only the user opens another one.
  await finishLoading();
  await vi.waitFor(() => expect(choice("Bakery")).toHaveProperty("disabled", false));
  localStorage.setItem("piggy.group", groups.own);
  await act(() => addChannels(db, id, [[own.linkedin, {}]]));
  await vi.waitFor(() => expect(chips()).toContain("+LinkedIn Alice"));
  expect(opened()).toBe("Bakery");
  await act(() => deleteGroup(db, groups.bakery));
  await vi.waitFor(() => expect(opened()).toBe("All accounts"));
});

test("whatever gets the post is in sight, and what has it already stays as it is", async () => {
  const { own, bakery, groups } = await accounts();
  localStorage.setItem("piggy.group", groups.bakery);
  const id = await open();
  // On another device.
  await act(() => addChannels(db, id, [[own.linkedin, {}]]));
  await vi.waitFor(() => expect(chips()).toContain("+LinkedIn Alice"));
  expect(opened()).toBe("Bakery");
  // It does not go away under the finger.
  await userEvent.click(screen.getByRole("checkbox", { name: "LinkedIn Alice" }));
  await vi.waitFor(() => expect(chips()).toContain("LinkedIn Alice"));
  expect(await channelsOf(id)).toEqual([]);
  expect(document.activeElement).toBe(screen.getByRole("checkbox", { name: "LinkedIn Alice" }));
  cleanup();

  const post = await open(own.bluesky, own.mastodon);
  const published: Partial<Delivery> = { post, channel: own.mastodon, state: "published" };
  await act(() => receive("delivery", deliveryLike(published)));
  await vi.waitFor(() =>
    expect(screen.getByRole("checkbox", { name: "Mastodon Alice" })).toHaveProperty(
      "disabled",
      true,
    ),
  );
  await userEvent.click(choice("Bakery"));
  await vi.waitFor(() =>
    expect(chips()).toEqual([
      "+Bluesky Bakery",
      "Facebook Bakery",
      "+Mastodon Alice",
      "Mastodon Bakery",
    ]),
  );
  expect(await channelsOf(post)).toEqual([own.mastodon, bakery.bluesky]);
});

test("nobody chooses for the user between two accounts, or one that does not work", async () => {
  const { own, bakery } = await accounts();
  const second = await channel("mastodon", "Shop");
  const broken = await channel("linkedin", "Shop", { state: "reconnect" });
  const gone = await channel("facebook", "Shop", { state: "gone" });
  const shop = [bakery.mastodon, second, broken, gone, own.bluesky];
  await receive("group", { name: "Shop", channels: shop });
  await receive("group", { name: "Nothing left", channels: [gone] });
  const id = await open(own.mastodon, own.linkedin, own.bluesky, bakery.facebook);
  expect(opened()).toBe("All accounts");
  expect(within(choices() as HTMLElement).queryByText("Nothing left")).toBeNull();
  await userEvent.click(choice("Shop"));
  await vi.waitFor(() =>
    expect(chips()).toEqual([
      "+Bluesky Alice",
      "LinkedIn Shop",
      "Mastodon Bakery",
      "Mastodon Shop",
    ]),
  );
  expect(await channelsOf(id)).toEqual([own.bluesky]);
  await screen.findByText(
    "Taken out without a replacement: Mastodon (Alice), LinkedIn (Alice) and Facebook (Bakery).",
  );
});

test("the channels of the last post are those of the open group", async () => {
  const { own, bakery } = await accounts();
  const asked = async (requested_at: number, ...channels: string[]) => {
    const post = newId();
    for (const channel of channels) {
      await receive("delivery", deliveryLike({ post, channel, requested_at }));
    }
  };
  await asked(100, ...Object.values(own));
  await asked(200, own.mastodon, own.linkedin);
  await asked(300, bakery.mastodon, bakery.bluesky, own.bluesky);
  const id = await open();
  expect(again()).toBe(
    "Same as last time: Bluesky (Alice), Bluesky (Bakery) and Mastodon (Bakery)",
  );
  // The one channel that the last post has in this group would save no press.
  await userEvent.click(choice("My own"));
  expect(again()).toBeUndefined();
  await userEvent.click(choice("Bakery"));
  expect(again()).toBe("Same as last time: Bluesky and Mastodon");
  // Another device does not change the button under the finger of the user.
  await act(() => asked(400, bakery.mastodon, bakery.facebook));
  expect(again()).toBe("Same as last time: Bluesky and Mastodon");
  await userEvent.click(screen.getByRole("button", { name: /^Same as last time/ }));
  await vi.waitFor(async () =>
    expect(await channelsOf(id)).toEqual([bakery.bluesky, bakery.mastodon]),
  );
  await screen.findByText("Chosen: Bluesky and Mastodon");
});

test("without a group, there is nothing to switch", async () => {
  await channel("mastodon", "Alice");
  await open();
  await screen.findByRole("checkbox");
  expect(choices()).toBeNull();
});

const publish = (where: string) =>
  userEvent.click(screen.getByRole("button", { name: `Publish now on ${where}` }));
const settingsOf = async (id: string, channel: string) =>
  (await storedPost(id))?.variants[channel]?.settings;

/** What is on its way to each channel, with its settings. */
async function published() {
  const entries = await db.outbox.toArray();
  return entries.flatMap(({ change }) =>
    change.type === "publish"
      ? change.deliveries.map(({ channel, settings, reminder }) => [channel, settings, reminder])
      : [],
  );
}

test("the settings move with the post, over those from an earlier switch", async () => {
  const { own, bakery } = await accounts();
  const settings = { spoiler_text: "Gluten", visibility: "unlisted" };
  const id = await open([own.mastodon, settings]);
  const old = { visibility: "public", sensitive: true };
  await act(() => saveSettings(db, id, bakery.mastodon, { settings: old }));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Alice)" });

  await userEvent.click(choice("Bakery"));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Bakery)" });
  expect(await settingsOf(id, bakery.mastodon)).toEqual(settings);
  expect(screen.queryByText(/settings moved/)).toBeNull();

  // What the user changes there comes back with the post.
  await act(() =>
    saveSettings(db, id, bakery.mastodon, {
      settings: { spoiler_text: null, visibility: "public" },
    }),
  );
  await userEvent.click(choice("My own"));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Alice)" });
  expect(await settingsOf(id, own.mastodon)).toEqual({ visibility: "public" });
});

test("settings that move are only news if they were news before", async () => {
  const { own, bakery } = await accounts();
  const id = await open([own.mastodon, { spoiler_text: "Gluten" }]);
  await userEvent.click(choice("Bakery"));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Bakery)" });

  // Nobody has looked at this.
  const changed = { spoiler_text: "Gluten", visibility: "public" };
  await act(() => saveSettings(db, id, bakery.mastodon, { settings: changed }));
  await userEvent.click(choice("My own"));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Alice)" });
  await publish("Mastodon (Alice)");
  await screen.findByText(/^This was changed since you last looked at it/);
  expect(await published()).toEqual([]);

  await userEvent.click(choice("Bakery"));
  await screen.findByRole("button", { name: "Publish now on Mastodon (Bakery)" });
  await publish("Mastodon (Bakery)");
  await vi.waitFor(async () =>
    expect(await published()).toEqual([[bakery.mastodon, changed, false]]),
  );
});

/** Two accounts on each network, and one group for each of them. The post goes to the first ones, with these settings. */
async function pairs(...list: [from: Partial<Channel>, to: Partial<Channel>, had: Settings][]) {
  const made = [];
  for (const [from, to, had] of list) {
    const [first, second] = [
      await receive("channel", channelLike({ name: "Alice", ...from })),
      await receive("channel", channelLike({ name: "Bakery", ...to })),
    ];
    made.push({ from: first, to: second, had });
  }
  await receive("group", { name: "My own", channels: made.map(({ from }) => from) });
  await receive("group", { name: "Bakery", channels: made.map(({ to }) => to) });
  const id = await open(...made.map(({ from, had }): [string, Settings] => [from, had]));
  return { id, from: made.map(({ from }) => from), to: made.map(({ to }) => to) };
}

test("an account keeps its own boards, and with another service its usual settings", async () => {
  const tools = [{ name: "boards", description: "", params: [] }];
  const pinterest = { service: "postiz", platform: "pinterest", tools } as const;
  const instagram = { service: "buffer", platform: "instagram" } as const;
  const { id, to } = await pairs(
    [
      pinterest,
      { ...pinterest, defaults: { board: "bread", title: "Old" } },
      { board: "holidays", title: "Buns" },
    ],
    [{ service: "postiz", platform: "instagram" }, instagram, { post_type: "story" }],
  );
  await userEvent.click(choice("Bakery"));
  await screen.findByText("Not all settings moved to Instagram (Bakery), so check them.");
  expect(await Promise.all(to.map((channel) => settingsOf(id, channel)))).toEqual([
    { board: "bread", title: "Buns" },
    { type: "post", shouldShareToFeed: true },
  ]);
});

test("nobody has to check settings that nobody chose", async () => {
  const { id, to } = await pairs([
    { service: "postiz", platform: "instagram" },
    { service: "buffer", platform: "instagram" },
    { post_type: "post" },
  ]);
  await userEvent.click(choice("Bakery"));
  await vi.waitFor(async () => expect(await channelsOf(id)).toEqual(to));
  await screen.findByText(/^Chosen: /);
  expect(screen.queryByText(/settings moved/)).toBeNull();
});

test("the choice of a reminder moves, but not what an account can only do like that", async () => {
  // Buffer cannot publish to a personal profile by itself, and to a page it can.
  const [profile, page, video] = [
    { platform: "instagram", reminders: "always" },
    { platform: "instagram", reminders: "choice" },
    { platform: "youtube", reminders: "choice" },
  ] as const;
  const { id, from, to } = await pairs([profile, page, {}], [video, video, {}]);
  const choose = (channel = "", reminder: boolean) =>
    act(() => saveSettings(db, id, channel, { reminder }));
  const move = async (group: string, channels: string[]) => {
    await userEvent.click(choice(group));
    await vi.waitFor(async () => expect(await channelsOf(id)).toEqual(channels));
  };
  const remindersOf = async (channels: string[]) => {
    const variants = (await storedPost(id))?.variants;
    return channels.map((channel) => variants?.[channel]?.reminder ?? null);
  };
  await choose(from[1], true);
  await move("Bakery", to);
  expect(await remindersOf(to)).toEqual([null, true]);
  await choose(to[0], false);
  await move("My own", from);
  await move("Bakery", to);
  expect(await remindersOf(to)).toEqual([false, true]);
});

test("what got lost stays in sight until the user does something about it", async () => {
  const linkedin = await channel("linkedin", "Alice");
  const { id } = await pairs([
    { service: "postiz", platform: "instagram" },
    { platform: "instagram" },
    { post_type: "story" },
  ]);
  await act(() => addChannels(db, id, [[linkedin, {}]]));
  await vi.waitFor(() => expect(chips()).toContain("+LinkedIn Alice"));
  await userEvent.click(choice("Bakery"));
  const settings = "Not all settings moved to Instagram (Bakery), so check them.";
  const both = `Taken out without a replacement: LinkedIn (Alice). ${settings}`;
  await screen.findByText(both);
  for (const name of ["Bakery", "All accounts", "Bakery"]) {
    await userEvent.click(choice(name));
    await act(() => inOrder(async () => {}));
    screen.getByText(both);
  }
  await userEvent.click(choice("All accounts"));
  await userEvent.click(screen.getByRole("checkbox", { name: "LinkedIn Alice" }));
  await screen.findByText(settings);
  await userEvent.click(screen.getByRole("checkbox", { name: "Instagram Bakery" }));
  await vi.waitFor(() => expect(screen.queryByText(settings)).toBeNull());
  expect(await channelsOf(id)).toEqual([linkedin]);
});

test("an account that makes room for one that has the post already is lost too", async () => {
  const { own, bakery } = await accounts();
  await open([own.mastodon, { spoiler_text: "Gluten" }], bakery.mastodon);
  await userEvent.click(choice("Bakery"));
  await screen.findByText("Taken out without a replacement: Mastodon (Alice).");
  cleanup();

  const post = await open(own.mastodon);
  const published: Partial<Delivery> = { post, channel: bakery.mastodon, state: "published" };
  await act(() => receive("delivery", deliveryLike(published)));
  await vi.waitFor(() => expect(chips()).toContain("+Mastodon Bakery"));
  await userEvent.click(choice("Bakery"));
  await screen.findByText("Taken out without a replacement: Mastodon (Alice).");
});

test("another destination than before is in front of the user before it gets the post", async () => {
  const tools = [{ name: "channels", description: "", params: [] }];
  const discord = { service: "postiz", platform: "discord", tools } as const;
  const { id, to } = await pairs([
    discord,
    { ...discord, defaults: { channel: "staff" } },
    { channel: "news" },
  ]);
  await userEvent.click(choice("Bakery"));
  await screen.findByRole("button", { name: "Publish now on Discord (Bakery)" });
  expect(await settingsOf(id, to[0] ?? "")).toEqual({ channel: "staff" });
  await publish("Discord (Bakery)");
  await screen.findByText(/^This was changed since you last looked at it/);
  expect(await published()).toEqual([]);
  await publish("Discord (Bakery)");
  await vi.waitFor(async () =>
    expect(await published()).toEqual([[to[0], { channel: "staff" }, false]]),
  );
});

test("a community only moves if it is the same one for the other account", async () => {
  const listOf = (subreddit: string) => [{ value: { subreddit, title: "Buns" } }];
  const lemmy = { service: "postiz", platform: "lemmy" } as const;
  const reddit = { service: "postiz", platform: "reddit" } as const;
  const { id, to } = await pairs(
    [lemmy, lemmy, { subreddit: listOf("12") }],
    [reddit, reddit, { subreddit: listOf("/r/pigs") }],
  );
  await userEvent.click(choice("Bakery"));
  await screen.findByText("Not all settings moved to Lemmy (Bakery), so check them.");
  const [ofLemmy, ofReddit] = await Promise.all(to.map((channel) => settingsOf(id, channel)));
  expect(ofLemmy?.subreddit).toBeUndefined();
  expect(ofReddit).toEqual({ subreddit: listOf("/r/pigs") });
});

test("a setting that nobody chose counts if the other account has another one", async () => {
  const { id, to } = await pairs([
    { service: "postiz", platform: "instagram" },
    { service: "postiz", platform: "instagram-standalone", defaults: { post_type: "story" } },
    { post_type: "post" },
  ]);
  await userEvent.click(choice("Bakery"));
  await screen.findByText(/^Not all settings moved to .*Bakery.*, so check them\.$/);
  expect(await settingsOf(id, to[0] ?? "")).toEqual({ post_type: "story" });
});

test("an account that gets the post while a switch waits for its turn stays", async () => {
  const { own, bakery } = await accounts();
  const post = await open(own.bluesky, own.mastodon);
  let goOn = () => {};
  inOrder(() => new Promise<void>((resolve) => (goOn = resolve)));
  await userEvent.click(choice("Bakery"));
  const published: Partial<Delivery> = { post, channel: own.mastodon, state: "published" };
  await act(() => receive("delivery", deliveryLike(published)));
  goOn();
  await vi.waitFor(async () =>
    expect(await channelsOf(post)).toEqual([own.mastodon, bakery.bluesky]),
  );
});

test("an account that a switch took out is news if it comes back", async () => {
  const { own, bakery } = await accounts();
  const id = await open(own.mastodon);
  await userEvent.click(choice("Bakery"));
  await vi.waitFor(async () => expect(await channelsOf(id)).toEqual([bakery.mastodon]));
  // On another device.
  await act(() => addChannels(db, id, [[own.mastodon, {}]]));
  await screen.findByRole("button", { name: "Publish now on 2 channels" });
  await publish("2 channels");
  await screen.findByText(/^This was changed since you last looked at it/);
  expect(await published()).toEqual([]);
});

test("the post also moves if the browser cannot remember the group", async () => {
  const { own, bakery } = await accounts();
  const id = await open(own.mastodon);
  vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
    throw new DOMException("It is full.", "QuotaExceededError");
  });
  await userEvent.click(choice("Bakery"));
  await vi.waitFor(async () => expect(await channelsOf(id)).toEqual([bakery.mastodon]));
});
