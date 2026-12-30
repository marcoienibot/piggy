import { useEffect, useState } from "react";
import { lookUp } from "../../connections/api";
import { db } from "../../sync/db";

interface Answer {
  output?: unknown;
  error?: string;
}

/** For so long, everything on the page goes by the same answer. */
const RECENT_MS = 60_000;

interface Kept {
  output: unknown;
  /** In milliseconds. */
  at: number;
}

const keyFor = (channel: string, tool: string, data: Record<string, string>) =>
  `lookup:${channel}:${tool}:${JSON.stringify(data)}`;

/** Asks Postiz or the network, and keeps the answer. */
export async function ask(channel: string, tool: string, data: Record<string, string>) {
  const output = await lookUp(channel, tool, data);
  const kept: Kept = { output, at: Date.now() };
  await db.meta.put({ key: keyFor(channel, tool, data), value: kept });
  return output;
}

/** What there is to choose from. The last answer is kept, so that the choices are there offline, too. */
export function useLookup(channel: string, tool: string | undefined, data: Record<string, string>) {
  const [answer, setAnswer] = useState<Answer>({});
  const [attempt, setAttempt] = useState(0);
  const wanted = JSON.stringify(data);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` is there to ask again
  useEffect(() => {
    if (!tool) {
      return;
    }
    let isGone = false;
    const show = (answer: Answer) => isGone || setAnswer(answer);
    const data = JSON.parse(wanted);
    show({});
    (async () => {
      const kept = (await db.meta.get(keyFor(channel, tool, data)))?.value as Kept | undefined;
      show({ output: kept?.output });
      if (kept && Date.now() - kept.at < RECENT_MS) {
        return;
      }
      try {
        show({ output: await ask(channel, tool, data) });
      } catch (error) {
        show(kept ? { output: kept.output } : { error: messageOf(error) });
      }
    })();
    return () => {
      isGone = true;
    };
  }, [channel, tool, wanted, attempt]);

  return { ...answer, retry: () => setAttempt((attempt) => attempt + 1) };
}

export function messageOf(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}
