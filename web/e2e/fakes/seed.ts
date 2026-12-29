import { type BufferChannel, FakeBuffer } from "./buffer.ts";
import { FakePostiz, type PostizChannel, type PostizTool } from "./postiz.ts";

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

/** Both services with a few channels, for the tests and for trying things out. */
export async function startFakes(ports: { buffer?: number; postiz?: number } = {}) {
  const [buffer, postiz] = [new FakeBuffer(), new FakePostiz()];
  buffer.channels = BUFFER_CHANNELS.map((channel) => ({ ...channel }));
  postiz.channels = POSTIZ_CHANNELS.map((channel) => ({ ...channel }));
  await Promise.all([buffer.start(ports.buffer), postiz.start(ports.postiz)]);
  return { buffer, postiz };
}
