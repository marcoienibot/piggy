import { useState } from "react";
import type { Progress } from "./progress";
import { now, toLocalInput } from "./time";

/** `next` is the next free one of the posting times. Which one that is can change at any moment. */
export type Choice = "now" | "next" | "later";

interface When {
  choice: Choice;
  /** Exactly. The field has no seconds, and an hour that the clocks repeat looks the same twice. */
  due: number;
  /** What the user typed into the field instead. */
  typed?: string;
  /** The time for which they started the draft. It is `due` whenever they come back to "Later". */
  planned?: number;
  /** The next free time that the user agreed to. Another one must not take its place without a question. */
  agreed?: number;
  /** By the user, for the next request. */
  isChosen: boolean;
  /** The last request. If it was taken back before it was sent, only this page knows it, so its time is lost with it. */
  last?: Progress;
}

/**
 * When the post goes out. It starts with the time of the last request, also if another device has taken that one back
 * while this page was open. But it never goes to "Now" by itself. Without a request, it starts with `planned`, if the user
 * has chosen that time for a new draft.
 */
export function useWhen(progress: Progress[], planned?: number) {
  const [when, setWhen] = useState(() => startOf(latestOf(progress), planned));
  const { choice, due, typed } = when;
  const isGone = when.last && progress.every(({ request }) => request !== when.last?.request);
  const last = latestOf(when.last && isGone ? [...progress, when.last] : progress);
  const isNews = last?.request !== when.last?.request || last?.state !== when.last?.state;
  if (isNews) {
    setWhen(when.isChosen ? { ...when, last } : after(last, when));
  }
  return {
    choice,
    agreed: when.agreed,
    /** The value of a `datetime-local` field. For each render anew, because the time zone can change while it is open. */
    get time() {
      return typed ?? toLocalInput(new Date(due * 1000));
    },
    due: typed === undefined ? due : undefined,
    /** `agreed` is the next free time that the page shows. */
    choose(choice: Choice, agreed?: number) {
      const due = when.planned ?? (isAhead(last) ? last.due_at : nextHour());
      setWhen({ ...when, choice, agreed, due, isChosen: true });
    },
    /** The page has told the user about this one, and waits for another press. */
    agree(agreed: number) {
      setWhen((now) => ({ ...now, agreed }));
    },
    setTime(typed: string) {
      setWhen({ ...when, typed, isChosen: true });
    },
    /** The post goes out with this choice, so it is over. The user can have made another one since then. */
    forget() {
      setWhen((now) => {
        const isSame = now.choice === choice && now.due === due && now.typed === typed;
        return isSame ? { ...now, isChosen: false } : now;
      });
    },
  };
}

/** A planned time is a choice of the user. So it stays when it has passed, and is refused like one that they typed. */
function startOf(last?: Progress, planned?: number): When {
  return last || planned === undefined
    ? after(last)
    : { choice: "later", due: planned, planned, isChosen: true };
}

function after(last?: Progress, before: Pick<When, "choice" | "due"> = START): When {
  const due = before.due > now() ? before.due : nextHour();
  return {
    choice: isAhead(last) ? "later" : before.choice,
    due: isAhead(last) ? last.due_at : due,
    isChosen: false,
    last,
  };
}

const START = { choice: "now", due: 0 } as const;

export function latestOf(progress: Progress[]): Progress | undefined {
  return progress.toSorted(latestFirst)[0];
}

/** For sorting. In the same second, the ids tell which one is later, as on the server. */
export function latestFirst(a: Progress, b: Progress) {
  return b.requested_at - a.requested_at || b.request.localeCompare(a.request);
}

function isAhead(last?: Progress): last is Progress & { due_at: number } {
  return (last?.due_at ?? 0) > now();
}

function nextHour() {
  const date = new Date();
  date.setHours(date.getHours() + 1, 0, 0, 0);
  // Five minutes would be too short to think about it.
  if (date.getTime() - Date.now() < 15 * 60_000) {
    date.setHours(date.getHours() + 1);
  }
  return Math.floor(date.getTime() / 1000);
}
