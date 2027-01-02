import { renderHook } from "@testing-library/react";
import * as piggyRules from "piggy-rules";
import { expect, test } from "vitest";
import { named } from "../channels/useChannels";
import { withPeople } from "../people/people";
import { db, getRow, type Media, type Post, type Segment, type Settings, view } from "../sync/db";
import { inOrder, savePost, saveVariant } from "../sync/mutations";
import { channelLike, receive, sendAll } from "./testing";
import { noteChoice, type Seen, useSeen } from "./useSeen";

const withAlice = (texts: Record<string, string>) =>
  withPeople(piggyRules, [{ name: "Alice", texts }]);
const rules = withAlice({ x: "@alice" });

const [X, LINKEDIN, FACEBOOK] = ["twitter", "linkedin", "facebook"].map((platform) =>
  named(platform, channelLike({ platform }), rules),
) as [NamedChannel, NamedChannel, NamedChannel];
type NamedChannel = ReturnType<typeof named>;

const image = (alt_text: string): Media => ({
  mime: "image/png",
  size: 1,
  width: 1,
  height: 1,
  alt_text,
  alt_source: "user",
  alt_problem: null,
});
const segments = (text: string, ...media_ids: string[]): Segment[] => [
  { id: "1", text, media_ids },
];
const variant = (own: Segment[] | null, settings: Settings = {}) => ({
  segments: own,
  settings,
  reminder: null,
});
const POST: Post = {
  segments: segments("For all"),
  copies: [],
  channels: [X.id, LINKEDIN.id],
  variants: {},
  origin: null,
  deleted_at: null,
};

type Page = Omit<Parameters<typeof useSeen>[1], "id" | "version" | "channels"> & {
  id?: string;
  version?: number;
};

/** What the page shows, one step after the other. */
function open(first: Partial<Post>, more: Partial<Page> = {}) {
  const seen: Seen = new Map();
  const post = { ...POST, ...first };
  let page: Page = { post, isThere: true, media: new Map(), rules, tab: null, ...more };
  const channelsOf = ({ channels }: Post) =>
    [X, LINKEDIN, FACEBOOK].filter(({ id }) => channels.includes(id));
  const use = (shown: Page) =>
    useSeen(seen, { id: "1", version: 1, channels: channelsOf(shown.post), ...shown });
  const { result, rerender } = renderHook(use, { initialProps: page });
  return {
    show(change: Partial<Page>) {
      page = { ...page, ...change };
      rerender(page);
    },
    change(change: Partial<Post>) {
      this.show({ post: { ...page.post, ...change } });
    },
    choose(channel: NamedChannel, settings: Settings | null) {
      noteChoice(seen, page, channel, settings);
    },
    leave: () => result.current.leave(),
    unseen: () => result.current.findUnseen(),
  };
}

test("a link that an image hides was not seen", () => {
  const settings = { linkAttachment: { url: "https://pigs.example" } };
  const withImage = segments("For LinkedIn", "a");
  const page = open(
    { variants: { [LINKEDIN.id]: variant(withImage, settings) } },
    { media: new Map([["a", image("A pig")]]) },
  );
  page.show({ tab: LINKEDIN.id });
  page.show({ tab: X.id });
  expect(page.unseen()).toBeUndefined();
  page.change({ variants: { [LINKEDIN.id]: variant(null, settings) } });
  expect(page.unseen()).toBe(LINKEDIN.id);
  page.show({ tab: LINKEDIN.id });
  expect(page.unseen()).toBeUndefined();

  // The text without the image is in front of the user, but not the link.
  page.change({ segments: withImage });
  page.show({ tab: null });
  expect(page.unseen()).toBeUndefined();
  page.change({ segments: segments("For LinkedIn") });
  expect(page.unseen()).toBe(LINKEDIN.id);
});

test("a channel that goes back to the shared text brings its alt texts", () => {
  const variants = {
    [X.id]: variant(segments("For X")),
    [LINKEDIN.id]: variant(segments("For LinkedIn")),
  };
  const media = (alt_text: string) => new Map([["a", image(alt_text)]]);
  const page = open({ segments: segments("For all", "a"), variants }, { media: media("A pig") });
  page.show({ tab: LINKEDIN.id });
  page.show({ tab: X.id });
  page.show({ media: media("A horse") });
  expect(page.unseen()).toBeUndefined();
  const { [X.id]: ofX = variant(null) } = variants;
  page.change({ variants: { [X.id]: ofX } });
  expect(page.unseen()).toBe(LINKEDIN.id);
});

test("an alt text of the shared text can change while no channel uses it", () => {
  const media = (alt_text: string) => new Map([["a", image(alt_text)]]);
  const variants = { [X.id]: variant(segments("For X")) };
  const page = open(
    { segments: segments("For all", "a"), channels: [X.id], variants },
    { media: media("A pig") },
  );
  page.show({ tab: X.id });
  page.show({ media: media("A horse") });
  page.choose(FACEBOOK, {});
  page.change({ channels: [X.id, FACEBOOK.id] });
  expect(page.unseen()).toBe(FACEBOOK.id);
});

test("a post can arrive after the page opened", () => {
  const variants = { [LINKEDIN.id]: variant(null, { firstComment: "Hidden" }) };
  for (const [origin, unseen] of [
    [null, undefined],
    ["Writer", LINKEDIN.id],
  ] as const) {
    const page = open({ segments: [], channels: [] }, { isThere: false });
    page.show({ post: { ...POST, variants, origin }, isThere: true });
    expect(page.unseen()).toBe(unseen);
  }
});

test("settings count as seen once the form is there", () => {
  const variants = { [LINKEDIN.id]: variant(null, { firstComment: "Hidden" }) };
  // The user wrote it all.
  const own = open({ variants }, { rules: undefined });
  own.show({ rules });
  expect(own.unseen()).toBeUndefined();

  const page = open({ variants, origin: "Writer" }, { rules: undefined });
  page.show({ tab: LINKEDIN.id });
  page.show({ rules, tab: null });
  expect(page.unseen()).toBe(LINKEDIN.id);
  page.show({ tab: LINKEDIN.id });
  page.show({ tab: null });
  expect(page.unseen()).toBeUndefined();
});

test("what the user chooses was seen", () => {
  const page = open({ channels: [X.id, FACEBOOK.id] });
  page.show({ tab: X.id });
  page.choose(FACEBOOK, null);
  page.change({ channels: [X.id] });

  // Somebody else adds it again.
  page.change({ channels: [X.id, FACEBOOK.id] });
  expect(page.unseen()).toBe(FACEBOOK.id);

  const start = { type: "post" };
  page.choose(FACEBOOK, start);
  page.change({ variants: { [FACEBOOK.id]: variant(null, start) } });
  expect(page.unseen()).toBeUndefined();
  page.choose(LINKEDIN, {});
  page.change({ channels: [X.id, LINKEDIN.id, FACEBOOK.id] });
  expect(page.unseen()).toBeUndefined();

  // It has something from an earlier time that is not in front of the user.
  page.choose(LINKEDIN, null);
  page.change({ channels: [X.id] });
  page.change({ variants: { [LINKEDIN.id]: variant(null, { firstComment: "Old" }) } });
  page.choose(LINKEDIN, {});
  page.change({ channels: [X.id, LINKEDIN.id] });
  expect(page.unseen()).toBe(LINKEDIN.id);
});

test("a handle can change while its text is not in front of the user", () => {
  const variants = { [X.id]: variant(segments("Hi @{Alice}")) };
  const page = open({ segments: segments("Bye @{Alice}"), variants });
  expect(page.unseen()).toBeUndefined();
  // This one is.
  page.show({ rules: withAlice({ x: "@alice", linkedin: "Alice from Acme" }) });
  expect(page.unseen()).toBeUndefined();
  page.show({ rules: withAlice({ x: "@rossi" }) });
  expect(page.unseen()).toBe(X.id);
  page.show({ tab: X.id });
  page.show({ tab: null });
  expect(page.unseen()).toBeUndefined();
  // The settings are another page, and this one opens again after that.
  const again = open({ variants }, { rules: withAlice({ x: "@bob" }) });
  expect(again.unseen()).toBeUndefined();
});

test("who somebody is on a channel is no news when the user chooses it", () => {
  const page = open({ segments: segments("Hi @{Alice}"), channels: [X.id] });
  page.show({ tab: X.id });
  page.choose(LINKEDIN, {});
  page.change({ channels: [X.id, LINKEDIN.id] });
  expect(page.unseen()).toBeUndefined();
  page.show({ rules: withAlice({ x: "@alice", linkedin: "Alice from Acme" }) });
  expect(page.unseen()).toBe(LINKEDIN.id);
});

/** Opens a post that is in the database. What the page shows of it only changes with `catchUp`. */
async function openStored(more: Partial<Page> = {}) {
  const id = await receive("post", POST);
  const stored = async () => {
    const row = await getRow(db, "post", id);
    return { post: view(row) ?? POST, version: row?.version };
  };
  const page = open({}, { id, ...(await stored()), ...more });
  return {
    ...page,
    id,
    async goTo(tab: string | null) {
      page.leave();
      await inOrder(async () => {});
      page.show({ tab });
    },
    catchUp: async () => page.show(await stored()),
  };
}

test("the last words in a tab stay seen while the page still shows what was there before them", async () => {
  const page = await openStored({ tab: X.id });
  await saveVariant(db, page.id, X.id, null, segments("For X"));
  await page.goTo(LINKEDIN.id);
  await saveVariant(db, page.id, LINKEDIN.id, null, segments("For LinkedIn"));
  await page.goTo(null);
  await page.catchUp();
  expect(page.unseen()).toBeUndefined();
});

test("what comes from elsewhere is news, also if the page was behind when the rules arrived", async () => {
  const page = await openStored({ rules: undefined });
  const everybody = segments("For everybody");
  await savePost(db, page.id, POST.segments, everybody);
  await page.goTo(X.id);
  page.show({ rules });
  await sendAll();
  const variants = { [LINKEDIN.id]: variant(null, { firstComment: "Hidden" }) };
  await receive("post", { ...POST, segments: everybody, variants }, page.id);
  await page.catchUp();
  expect(page.unseen()).toBe(LINKEDIN.id);
});

test("a channel that the user takes out while the page is behind is news if it comes back", async () => {
  const page = await openStored({ tab: X.id });
  await saveVariant(db, page.id, X.id, null, segments("For X"));
  await page.goTo(LINKEDIN.id);
  page.choose(X, null);
  // For another reason, the page renders again before it has what the user did.
  page.show({});
  await page.catchUp();
  expect(page.unseen()).toBe(X.id);
});
