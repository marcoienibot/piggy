import {
  type Check,
  catalog,
  check,
  clean,
  find,
  form,
  isOffered,
  sameAccounts,
} from "piggy-rules";
import { expect, onTestFinished, test, vi } from "vitest";
import { named } from "../../channels/useChannels";
import type { Channel, Settings } from "../../sync/db";
import { channelLike } from "../testing";
import { fieldsFor, initialSettings, settingsForCopy } from "./fields";
import { optionsOf } from "./lookups";
import { changeAt, valueAt } from "./paths";

const rules = { check, clean, find, form, isOffered, sameAccounts };

function fields(channel: Partial<Channel>, settings: Settings = {}, reminder = false) {
  const segments = [{ id: "1", text: "Hello", media_ids: [] }];
  const post = { segments, settings, reminder };
  return fieldsFor(rules, named("1", channelLike(channel), rules), post, new Map());
}

const start = (channel: Partial<Channel>) =>
  initialSettings(rules, named("1", channelLike(channel), rules));

const pathsOf = (fields: { path: string }[]) => fields.map(({ path }) => path);

const tool = (name: string) => ({ name, description: "", params: [] });

test("reads and changes settings inside of settings", () => {
  const settings = { subreddit: [{ value: { title: "A" } }, { value: { title: "B" } }], other: 1 };
  expect(valueAt(settings, "subreddit.1.value.title")).toBe("B");
  expect(valueAt(settings, "subreddit.2.value.title")).toBeUndefined();
  expect(changeAt(settings, "subreddit.1.value.title", "C")).toEqual({
    subreddit: [{ value: { title: "A" } }, { value: { title: "C" } }],
  });
  expect(changeAt({}, "detailsOffer.code", "PIG")).toEqual({ detailsOffer: { code: "PIG" } });
  // The server removes a setting that is `null`.
  expect(changeAt({ detailsOffer: { code: "PIG" } }, "detailsOffer.code", null)).toEqual({
    detailsOffer: null,
  });
});

test("offers the boards of Buffer, and asks Postiz for its own", () => {
  const boards = [{ id: "board-1", name: "Ideas" }];
  const inBuffer = fields({ platform: "pinterest", boards });
  expect(inBuffer.find(({ path }) => path === "boardServiceId")).toMatchObject({
    kind: "lookup",
    required: true,
    options: [{ value: "board-1", label: "Ideas" }],
  });
  const inPostiz = { service: "postiz", platform: "pinterest" } as const;
  const [board] = fields({ ...inPostiz, tools: [tool("boards")] });
  expect(board).toMatchObject({ path: "board", kind: "lookup", lookup: { tool: "boards" } });
  // Without the tool the user has to write it.
  expect(fields(inPostiz)[0]).toMatchObject({ path: "board", kind: "text" });
});

test("offers what a post on Bluesky can have, in words for people", () => {
  const shown = fields({ service: "direct", platform: "bluesky" });
  const labels = shown.map(({ label, options }) => [label, options?.map(({ label }) => label)]);
  expect(labels).toEqual([
    [
      "Who can reply",
      ["Everyone", "People you mention", "People you follow", "Your followers", "Nobody"],
    ],
    ["Content warning", ["Suggestive", "Nudity", "Adult", "Graphic media"]],
  ]);
  // The others keep their own words.
  const inPostiz = fields({ service: "postiz", platform: "x" });
  const replies = inPostiz.find(({ path }) => path === "who_can_reply_post");
  expect(replies?.options?.map(({ label }) => label)).toContain("Following");
});

test("shows a setting only while it means something", () => {
  const google = (settings: Settings) =>
    pathsOf(fields({ platform: "googlebusiness" }, settings)).filter((path) =>
      path.startsWith("details"),
    );
  expect(google({ type: "event" })).toContain("detailsEvent.title");
  expect(google({ type: "event" })).not.toContain("detailsOffer.title");
});

test("shows what only the schema of Postiz has", () => {
  const schema = {
    properties: {
      __type: { type: "string" },
      canonical_url: { type: "string", description: "Where it was first" },
      mood: { enum: ["VERY_HAPPY", "sad"] },
      picture: { type: "object" },
    },
    required: ["mood"],
  };
  const known = fields({ service: "postiz", platform: "something-new", schema });
  expect(known).toMatchObject([
    { path: "canonical_url", kind: "url", required: false, isExtra: true },
    { path: "mood", kind: "choice", required: true, isExtra: false },
  ]);
  expect(known[0]?.help).toBe("Where it was first");
  expect(known[1]?.options?.[0]).toEqual({ value: "VERY_HAPPY", label: "Very happy" });
});

test("shows every setting that an agent can choose", () => {
  // Whoever publishes the post would not notice another one. The server refuses those from agents.
  const isInside = (check: Check) =>
    typeof check === "object" && "object" in check && check.object.length === 0;
  const ofCommunity = ["subreddit", "id", "is_flair_required", "flair"];
  for (const { service, platform, settings } of catalog()) {
    // Some mean something only for one kind of post.
    const kinds = settings.flatMap(({ path, check }) =>
      typeof check === "object" && "one_of" in check && !path.includes(".")
        ? check.one_of.map((value) => ({ [path]: value }))
        : [],
    );
    const ofItem = (type: string) => ({ subreddit: [{ value: { type } }] });
    const tries: Settings[] = [{}, ofItem("self"), ofItem("link"), ...kinds];
    const shown = new Set(
      tries.flatMap((settings) =>
        fields({ service, platform: platform.id }, settings).map(({ path }) =>
          path.replace(".0.", "[]."),
        ),
      ),
    );
    const hidden = settings.filter(
      ({ path, check }) =>
        isOffered(path) &&
        !isInside(check) &&
        !path.endsWith("[]") &&
        !ofCommunity.includes(path.replace("subreddit[].value.", "")) &&
        !shown.has(path),
    );
    expect(hidden.map(({ path }) => `${platform.id} ${path}`)).toEqual([]);
  }
});

test("starts with the choices of the last post, and without its texts", () => {
  const defaults = { boardServiceId: "board-1", title: "Old title", url: "https://old.example" };
  const boards = [{ id: "board-1", name: "Ideas" }];
  expect(start({ platform: "pinterest", boards, defaults })).toEqual({ boardServiceId: "board-1" });

  const community = {
    subreddit: "/r/pigs",
    type: "self",
    title: "Old",
    url: "https://old.example",
  };
  const last = { subreddit: [{ value: community }] };
  expect(start({ service: "postiz", platform: "reddit", defaults: last })).toEqual({
    subreddit: [{ value: { subreddit: "/r/pigs", type: "self" } }],
  });
});

test("says for every article how much of it AI wrote", () => {
  const devto = { service: "direct", platform: "devto" } as const;
  const defaults = { title: "Old", tags: ["pigs"], ai_disclosure_level: "no_ai" };
  expect(start({ ...devto, defaults })).toEqual({});
  const known = fields(devto);
  expect(pathsOf(known)).toEqual([
    "title",
    "tags",
    "ai_disclosure_level",
    "description",
    "series",
    "canonical",
  ]);
  expect(known.find(({ path }) => path === "ai_disclosure_level")).toMatchObject({
    label: "How much of it AI wrote",
    kind: "choice",
    required: true,
    options: [
      { value: "no_ai", label: "Nothing" },
      { value: "some_ai", label: "Some of it, or it helped" },
      { value: "fully_autonomous", label: "All of it" },
      { value: "not_disclosed", label: "I do not want to say" },
    ],
  });
});

test("a copy keeps the settings, but not how much AI wrote or where the text was first", () => {
  const url = "https://acme.example/mud";
  const settings = { title: "Mud", tags: ["pigs"], link: url, linkAttachment: { url } };
  const ofOnePost = { ai_disclosure_level: "no_ai", canonical: url, sourceUrl: url };
  expect(settingsForCopy({ ...settings, ...ofOnePost })).toEqual(settings);
});

test("a copy keeps the dates of an event unless it is over", () => {
  vi.useFakeTimers({ now: new Date("2026-05-02T12:00:00"), toFake: ["Date"] });
  onTestFinished(() => void vi.useRealTimers());
  const moment = (day: string) => new Date(`2026-${day}:00:00`).toISOString();
  const buffer = (startDate: string, endDate: string) => ({
    type: "event",
    detailsEvent: { title: "Fair", startDate, endDate },
  });
  const isNow = buffer(moment("05-01T10"), moment("05-02T13"));
  expect(settingsForCopy(isNow)).toEqual(isNow);
  expect(settingsForCopy(buffer(moment("05-01T10"), moment("05-02T11")))).toEqual({
    type: "event",
    detailsEvent: { title: "Fair" },
  });

  const postiz = (eventEndDate: string) => ({ eventStartDate: "2026-05-01", eventEndDate });
  expect(settingsForCopy(postiz("2026-05-02"))).toEqual(postiz("2026-05-02"));
  expect(settingsForCopy(postiz("2026-05-01"))).toEqual({});
  // What nobody understands is for the user to correct.
  expect(settingsForCopy(postiz("In spring"))).toEqual(postiz("In spring"));
});

test("offers the categories of a site, and takes the names of its tags", () => {
  const site = { service: "direct", platform: "wordpress", tools: [tool("categories")] } as const;
  const channel = { ...site, tools: [...site.tools] };
  const known = fields(channel);
  expect(known).toMatchObject([
    { path: "title", kind: "text", required: true },
    { path: "excerpt", kind: "text", required: false },
    { path: "categories", kind: "tags", lookup: { tool: "categories", several: "ids" } },
    { path: "tags", kind: "words" },
  ]);
  // Each of them has a rule, but no field of its own.
  expect(fields(channel, { categories: [4], tags: ["pigs", "mud"] })).toEqual(known);
  const defaults = { title: "Old", categories: [4], tags: ["pigs"] };
  expect(start({ ...channel, defaults })).toEqual({ categories: [4] });
});

test("every item of a list in Postiz has a field", () => {
  const site = { service: "postiz", platform: "wordpress" } as const;
  const known = fields(site, { categories: [4, 5], tags: [6] });
  const numbers = known.filter(({ kind }) => kind === "number");
  expect(pathsOf(numbers)).toEqual(["categories.0", "categories.1", "tags.0"]);
});

test("chooses what almost everybody wants, but not who can see a video", () => {
  expect(start({ platform: "instagram" })).toEqual({ type: "post", shouldShareToFeed: true });
  expect(start({ platform: "youtube" })).not.toHaveProperty("privacy");
});

test("understands every way in which the tools of Postiz name their choices", () => {
  expect(optionsOf([{ id: 1, name: "One" }, { value: "2", label: "Two" }, "three", {}])).toEqual([
    { value: 1, label: "One" },
    { value: "2", label: "Two" },
    { value: "three", label: "three" },
  ]);
  expect(optionsOf("an error message")).toEqual([]);
});
