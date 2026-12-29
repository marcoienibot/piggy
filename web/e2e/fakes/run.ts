import { createInterface } from "node:readline";
import { startFakes } from "./seed.ts";
import type { Trouble } from "./server.ts";

/** Runs both fakes to try Piggy by hand. See "Develop" in the README. */
const { buffer, postiz } = await startFakes({ buffer: 4801, postiz: 4802 });

console.log(`Start Piggy with:

  PIGGY_BUFFER_API=${buffer.url} PIGGY_BUFFER_UPLOADS=${buffer.url} piggy

Then connect in the settings:

  Buffer: ${[...buffer.keys.keys()][0]}
  Postiz: ${postiz.key} at ${postiz.url}

Make the next post fail by typing the service and what goes wrong, for example "buffer hang":

  hang        accepts the post and never answers
  drop-after  accepts the post and closes the connection
  drop        closes the connection before it reads the post
  refuse      says no
  limit       says that there were too many requests
  crash       has an error of its own
`);

const TROUBLES: string[] = ["hang", "drop-after", "drop", "refuse", "limit", "crash"];

for await (const line of createInterface({ input: process.stdin })) {
  const [service, trouble = ""] = line.trim().split(/\s+/);
  const fake = { buffer, postiz }[service ?? ""];
  if (fake && TROUBLES.includes(trouble)) {
    fake.trouble = trouble as Trouble;
    console.log(`The next post through ${service} gets “${trouble}”.`);
  } else {
    console.log("Type for example “postiz refuse”.");
  }
}
