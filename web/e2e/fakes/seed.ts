import { FakeBluesky } from "./bluesky.ts";
import { type BufferChannel, FakeBuffer } from "./buffer.ts";
import { FakeDevto } from "./devto.ts";
import { FakeDiscord } from "./discord.ts";
import { FakeMastodon } from "./mastodon.ts";
import { FakePostiz, type PostizChannel, type PostizTool } from "./postiz.ts";
import { FakeTelegram } from "./telegram.ts";
import { FakeWordPress } from "./wordpress.ts";

const BUFFER_CHANNELS: BufferChannel[] = [
  {
    id: "buffer-x",
    service: "twitter",
    name: "acme",
    displayName: "Acme",
    type: "profile",
    metadata: { __typename: "TwitterMetadata", subscriptionType: null },
  },
  {
    id: "buffer-linkedin",
    service: "linkedin",
    name: "acme-inc",
    displayName: "Acme Inc",
    type: "page",
  },
  {
    id: "buffer-instagram",
    service: "instagram",
    name: "acme.photos",
    displayName: "Acme Photos",
    type: "business",
    metadata: { __typename: "InstagramMetadata", defaultToReminders: false },
  },
  {
    id: "buffer-pinterest",
    service: "pinterest",
    name: "acme",
    displayName: "Acme",
    type: "business",
    metadata: {
      __typename: "PinterestMetadata",
      boards: [
        { id: "1", serviceId: "board-ideas", name: "Ideas", url: "", description: "", avatar: "" },
        { id: "2", serviceId: "board-tools", name: "Tools", url: "", description: "", avatar: "" },
      ],
    },
  },
  {
    id: "buffer-youtube",
    service: "youtube",
    name: "Acme TV",
    displayName: "Acme TV",
    type: "account",
    metadata: { __typename: "YoutubeMetadata", defaultToReminders: true },
  },
  {
    id: "buffer-bluesky",
    service: "bluesky",
    name: "acme.example",
    displayName: "Acme",
    type: "profile",
  },
];

const NO_SETTINGS = "No additional settings required";
const text = { type: "string" };

function tool(
  methodName: string,
  description: string,
  params: string[],
  run: PostizTool["run"],
): PostizTool {
  const dataSchema = params.map((key) => ({ key, type: "string", description: key }));
  return { methodName, description, dataSchema, run };
}

const SUBREDDITS = ["/r/pigs", "/r/farming", "/r/smallbusiness"];

const POSTIZ_CHANNELS: PostizChannel[] = [
  {
    id: "postiz-mastodon",
    identifier: "mastodon",
    name: "Acme",
    profile: "acme",
    maxLength: 500,
    settings: NO_SETTINGS,
    tools: [],
  },
  {
    id: "postiz-reddit",
    identifier: "reddit",
    name: "u/acme",
    profile: "acme",
    maxLength: 10_000,
    settings: {
      type: "object",
      properties: { subreddit: { type: "array", minItems: 1, items: { type: "object" } } },
      required: ["subreddit"],
    },
    tools: [
      tool("subreddits", "Get list of subreddits with information", ["word"], ({ word = "" }) =>
        SUBREDDITS.filter((name) => name.includes(word.toLowerCase())).map((name) => ({
          id: name,
          name,
          title: name.slice(3),
        })),
      ),
      tool(
        "restrictions",
        "Get list of flairs and restrictions for a subreddit",
        ["subreddit"],
        ({ subreddit }) =>
          subreddit === "/r/pigs"
            ? {
                subreddit,
                allow: ["self", "media"],
                is_flair_required: true,
                flairs: [
                  { id: "flair-1", name: "Cute" },
                  { id: "flair-2", name: "Question" },
                ],
              }
            : { subreddit, allow: ["self", "link"], is_flair_required: false, flairs: [] },
      ),
    ],
  },
  {
    id: "postiz-discord",
    identifier: "discord",
    name: "Acme community",
    profile: "",
    maxLength: 1980,
    settings: {
      type: "object",
      properties: { channel: { ...text, minLength: 1, description: "Channel must be an id" } },
      required: ["channel"],
    },
    tools: [
      tool("channels", "Channels", [], () => [
        { id: "discord-general", name: "general" },
        { id: "discord-news", name: "news" },
      ]),
    ],
  },
  {
    // The same account as in Buffer.
    id: "postiz-bluesky",
    identifier: "bluesky",
    name: "Acme",
    profile: "acme.example",
    maxLength: 300,
    settings: NO_SETTINGS,
    tools: [],
  },
  {
    id: "postiz-pinterest",
    identifier: "pinterest",
    name: "Acme Shop",
    profile: "acmeshop",
    maxLength: 500,
    settings: {
      type: "object",
      properties: {
        title: { ...text, maxLength: 100 },
        link: text,
        dominant_color: { ...text, description: "In hexadecimal, such as #6E7874" },
        board: { ...text, minLength: 1, description: "board must be an id" },
      },
      required: ["board"],
    },
    tools: [
      tool("boards", "List of boards", [], () => [
        { id: "board-1", name: "New arrivals" },
        { id: "board-2", name: "Classics" },
      ]),
    ],
  },
  {
    id: "postiz-telegram",
    identifier: "telegram",
    name: "Acme News",
    profile: "acmenews",
    maxLength: 4096,
    settings: NO_SETTINGS,
    tools: [],
  },
];

const MASTODON_SCOPES = ["profile", "read:statuses", "write:statuses", "write:media"];

const PORTS = {
  buffer: 0,
  postiz: 0,
  mastodon: 0,
  bluesky: 0,
  telegram: 0,
  discord: 0,
  devto: 0,
  wordpress: 0,
};

/**
 * Buffer and Postiz with a few channels, a Mastodon and a Bluesky with two accounts each, a Telegram with a bot that is in
 * a channel and in a private group, a Discord with a bot on a server, a Dev.to and a site with WordPress, for the tests and
 * for trying things out.
 */
export async function startFakes(ports: typeof PORTS = PORTS) {
  const fakes = {
    buffer: new FakeBuffer(),
    postiz: new FakePostiz(),
    mastodon: new FakeMastodon(),
    bluesky: new FakeBluesky(),
    telegram: new FakeTelegram(),
    discord: new FakeDiscord(),
    devto: new FakeDevto(),
    wordpress: new FakeWordPress(),
  };
  const { buffer, postiz, mastodon, bluesky, telegram, discord, devto, wordpress } = fakes;
  buffer.channels = BUFFER_CHANNELS.map((channel) => ({ ...channel }));
  postiz.channels = POSTIZ_CHANNELS.map((channel) => ({ ...channel }));
  mastodon.accounts = [
    { id: "101", username: "acme", display_name: "Acme" },
    { id: "102", username: "bakery", display_name: "The Bakery" },
  ];
  for (const { id, username } of mastodon.accounts) {
    const token = { account: id, application: "Piggy", scopes: MASTODON_SCOPES };
    mastodon.tokens.set(`${username}-token`, token);
  }
  bluesky.accounts = [
    {
      // The same account as in Buffer and Postiz.
      did: "did:plc:acmeacmeacmeacmeacmeacme",
      handle: "acme.example",
      displayName: "Acme",
      appPasswords: ["acme-acme-acme-acme"],
    },
    {
      did: "did:plc:bakerybakerybakerybakery",
      handle: "bakery.example.com",
      displayName: "The Bakery",
      appPasswords: ["bake-bake-bake-bake"],
    },
  ];
  for (const { did, displayName } of bluesky.accounts) {
    const profile = { $type: "app.bsky.actor.profile", displayName };
    bluesky.records.set(`at://${did}/app.bsky.actor.profile/self`, profile);
  }
  telegram.tokens.add("123456:acme-token");
  telegram.chats = [
    { id: -1001000000001, type: "channel", title: "Acme News", username: "acmenews" },
    { id: -1001000000002, type: "supergroup", title: "Friends of Acme" },
    { id: -1001000000003, type: "channel", title: "Other News", username: "othernews" },
  ];
  telegram.roles.set(-1001000000002, "member");
  telegram.roles.set(-1001000000001, "administrator");
  discord.tokens.add("acme-token");
  discord.servers = [{ id: "100", name: "Acme" }];
  const inAcme = { server: "100", type: 0, isOpen: true };
  discord.channels = [
    { ...inAcme, id: "200", name: "news" },
    { ...inAcme, id: "201", name: "announcements", type: 5 },
    { ...inAcme, id: "202", name: "questions", type: 15 },
    { ...inAcme, id: "203", name: "team", isOpen: false },
  ];
  devto.users.set("acme-key", { id: 7, username: "acme", name: "Acme" });
  wordpress.users = [
    { id: 3, username: "acme", password: "pigs like mudd more than rain", canPublish: true },
    { id: 4, username: "guest", password: "cows like hays more than mudd", canPublish: false },
  ];
  wordpress.categories.set(5, "Farm life").set(6, "Bread &amp; butter");
  await Promise.all([
    buffer.start(ports.buffer),
    postiz.start(ports.postiz),
    mastodon.start(ports.mastodon),
    bluesky.start(ports.bluesky),
    telegram.start(ports.telegram),
    discord.start(ports.discord),
    devto.start(ports.devto),
    wordpress.start(ports.wordpress),
  ]);
  return fakes;
}
