import { afterEach, beforeEach, expect, test } from "vitest";
import { saveAltText, saveSettings } from "../src/sync/mutations";
import { attach, draft, expectStates, PNG, publishAll, World } from "./world";

let world: World;

beforeEach(async () => {
  world = await World.start();
});
afterEach(() => world.stop());

test("an article goes out on Dev.to, with a cover and at the speed that it takes", async () => {
  const phone = await world.device();
  await expect(world.devtoAccount(phone, "wrong")).rejects.toThrow(
    /Dev\.to does not accept this API key/,
  );
  const devto = await world.devtoAccount(phone);
  expect(devto).toMatchObject({ platform: "devto", name: "Acme", handle: "acme" });
  const settings = {
    title: "Why pigs are great",
    tags: ["pigs", "farming"],
    ai_disclosure_level: "no_ai",
    description: "They are",
    series: "Animals",
    canonical: "https://blog.example/pigs/",
  };
  const id = await draft(phone, "# Pigs\n\nThey are **great**.", [[devto, settings]]);
  await attach(phone, id);
  await publishAll(phone, id, null, [devto]);
  await expectStates(phone, id, "published");
  const [delivery] = await phone.deliveries(id);
  const url = "https://dev.example/acme/why-pigs-are-great-rs";
  expect(delivery).toMatchObject({ url, error: null, parts: ["1000"] });

  const [article, ...others] = world.devto.articles;
  expect(others).toEqual([]);
  const { canonical, ai_disclosure_level: disclosure, ...same } = settings;
  const body = "# Pigs\n\nThey are **great**.";
  expect(article).toMatchObject({ ...same, body, canonical, disclosure });
  expect(world.devto.images.get(article?.cover ?? "")).toEqual(PNG);
});

test("a post goes to a site with WordPress, with a cover, categories and tags", async () => {
  const phone = await world.device();
  await expect(world.site(phone, "guest")).rejects.toThrow(/This user cannot publish posts/);
  const site = await world.site(phone);
  expect(site).toMatchObject({ name: "Acme & Friends", handle: "acme@blog.example" });
  const { output } = await phone.call("POST", `/api/channels/${site.id}/lookup`, {
    tool: "categories",
    data: {},
  });
  expect(output).toContainEqual({ id: 6, name: "Bread & butter" });

  world.wordpress.tags.set(9, "Pigs");
  const settings = { title: "Why pigs are great", categories: [5], tags: ["pigs", "mud"] };
  const id = await draft(phone, "They are **great**:\nhttps://blog.example/pigs", [
    [site, settings],
  ]);
  const media = await attach(phone, id);
  await saveAltText(phone.db, media, id, "", "A pig");
  await publishAll(phone, id, null, [site]);
  await expectStates(phone, id, "published");
  const [delivery] = await phone.deliveries(id);
  const url = "https://blog.example/why-pigs-are-great/";
  expect(delivery).toMatchObject({ url, error: null, parts: ["300"] });

  const [post, ...others] = world.wordpress.posts;
  expect(others).toEqual([]);
  const link = '<a href="https://blog.example/pigs">https://blog.example/pigs</a>';
  expect(post).toMatchObject({
    author: 3,
    status: "publish",
    title: "Why pigs are great",
    content: `<p>They are <strong>great</strong>:<br />\n${link}</p>\n`,
    categories: [5],
  });
  expect(post?.tags.map((id) => world.wordpress.tags.get(id))).toEqual(["Pigs", "mud"]);
  const [file] = world.wordpress.files;
  expect(file).toMatchObject({ id: post?.featured_media, altText: "A pig", content: PNG });
});

test("a retry publishes the draft that the first try left there", async () => {
  const phone = await world.device();
  const targets = [await world.devtoAccount(phone), await world.site(phone)] as const;
  const [devto, site] = targets;
  const id = await draft(phone, "Hello", [
    [devto, { title: "Pigs", ai_disclosure_level: "some_ai" }],
    [site, { title: "Pigs" }],
  ]);
  world.devto.trouble = "refuse";
  world.wordpress.trouble = "refuse";
  await publishAll(phone, id, null, [...targets]);
  await expectStates(phone, id, "failed", "failed");
  const errors = (await phone.deliveries(id)).map(({ error }) => error);
  expect(errors.sort()).toEqual([
    "Dev.to refused this: Title is not what this community wants to have",
    "WordPress refused this: Sorry, you are not allowed to publish this.",
  ]);
  expect(world.devto.articles[0]?.publishedAt).toBeUndefined();
  expect(world.wordpress.posts[0]?.status).toBe("draft");

  for (const { id: channel } of targets) {
    await saveSettings(phone.db, id, channel, { settings: { title: "Cows" } });
  }
  await phone.write(id, "Better");
  await publishAll(phone, id, null, [...targets]);
  await expectStates(phone, id, "published", "published");
  expect(world.devto.articles).toMatchObject([{ title: "Cows", body: "Better" }]);
  expect(world.wordpress.posts).toMatchObject([{ title: "Cows", content: "<p>Better</p>\n" }]);
});
