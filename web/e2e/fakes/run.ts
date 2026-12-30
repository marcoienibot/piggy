import { createInterface } from "node:readline";
import { startFakes } from "./seed.ts";
import type { Trouble } from "./server.ts";

/** Runs the fakes to try Piggy by hand. See "Develop" in the README. */
const fakes = await startFakes({
  buffer: 4801,
  postiz: 4802,
  mastodon: 4803,
  bluesky: 4804,
  telegram: 4805,
  discord: 4806,
  devto: 4807,
  wordpress: 4808,
});
const { buffer, postiz, mastodon, bluesky, telegram, discord, devto, wordpress } = fakes;
const logins = bluesky.accounts.map(
  ({ handle, appPasswords }) => `${handle} with ${appPasswords[0]}`,
);
const [author] = wordpress.users;

console.log(`Start Piggy with:

  PIGGY_BUFFER_API=${buffer.url} PIGGY_BUFFER_UPLOADS=${buffer.url} \\
  PIGGY_BLUESKY_API=${bluesky.url} PIGGY_BLUESKY_DIRECTORY=${bluesky.url} \\
  PIGGY_BLUESKY_VIDEO=${bluesky.url} PIGGY_TELEGRAM_API=${telegram.url} \\
  PIGGY_DISCORD_API=${discord.url}/api/v10 PIGGY_DEVTO_API=${devto.url} piggy

Then connect in the settings what you want to try:

  Mastodon:  ${[...mastodon.tokens.keys()].join(" or ")} at ${mastodon.url}
  Bluesky:   ${logins.join(" or ")}
  Telegram:  ${[...telegram.tokens][0]} for @acmenews, or let Piggy find the chats
  Discord:   ${[...discord.tokens][0]}, and let Piggy find the channels
  Dev.to:    ${[...devto.users.keys()][0]}
  WordPress: ${author?.username} with “${author?.password}” at ${wordpress.url}
  Buffer:    ${[...buffer.keys.keys()][0]}
  Postiz:    ${postiz.key} at ${postiz.url}

Make the next post fail by typing where and what goes wrong, for example "mastodon hang":

  hang        accepts the post and never answers
  drop-after  accepts the post and closes the connection
  drop        closes the connection before it reads the post
  refuse      says no
  limit       says that there were too many requests
  crash       has an error of its own
`);

const TROUBLES: string[] = ["hang", "drop-after", "drop", "refuse", "limit", "crash"];

for await (const line of createInterface({ input: process.stdin })) {
  const [place, trouble = ""] = line.trim().split(/\s+/);
  const fake = Object.entries(fakes).find(([name]) => name === place)?.[1];
  if (fake && TROUBLES.includes(trouble)) {
    fake.trouble = trouble as Trouble;
    console.log(`The next post to ${place} gets “${trouble}”.`);
  } else {
    console.log("Type for example “postiz refuse”.");
  }
}
