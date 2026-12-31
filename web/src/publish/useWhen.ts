import { useState } from "react";
import type { Progress } from "./progress";
import { now, toLocalInput } from "./time";

interface When {
  isLater: boolean;
  /** Exactly. The field has no seconds, and an hour that the clocks repeat looks the same twice. */
  due: number;
  /** What the user typed into the field instead. */
  typed?: string;
  /** By the user, for the next request. */
  isChosen: boolean;
  /** The last request. If it was taken back before it was sent, only this page knows it, so its time is lost with it. */
  last?: Progress;
}

/**
 * When the post goes out. It starts with the time of the last request, also if another device has taken that one back
 * while this page was open. But it never goes from "Later" to "Now" by itself.
 */
export function useWhen(progress: Progress[]) {
  const [when, setWhen] = useState(() => after(latestOf(progress)));
  const { isLater, due, typed } = when;
  const isGone = when.last && progress.every(({ request }) => request !== when.last?.request);
  const last = latestOf(when.last && isGone ? [...progress, when.last] : progress);
  const isNews = last?.request !== when.last?.request || last?.state !== when.last?.state;
  if (isNews) {
    setWhen(when.isChosen ? { ...when, last } : after(last, when));
  }
  return {
    isLater,
    /** The value of a `datetime-local` field. */
    time: typed ?? toLocalInput(new Date(due * 1000)),
    due: typed === undefined ? due : undefined,
    choose(isLater: boolean) {
      setWhen({ ...when, isLater, due: isAhead(last) ? last.due_at : nextHour(), isChosen: true });
    },
    setTime(typed: string) {
      setWhen({ ...when, typed, isChosen: true });
    },
    /** The post goes out with this choice, so it is over. The user can have made another one since then. */
    forget() {
      setWhen((now) => {
        const isSame = now.isLater === isLater && now.due === due && now.typed === typed;
        return isSame ? { ...now, isChosen: false } : now;
      });
    },
  };
}

function after(last?: Progress, before = { isLater: false, due: 0 }): When {
  const due = before.due > now() ? before.due : nextHour();
  return {
    isLater: before.isLater || isAhead(last),
    due: isAhead(last) ? last.due_at : due,
    isChosen: false,
    last,
  };
}

/** In the same second, the ids tell which one is later, as on the server. */
function latestOf(progress: Progress[]): Progress | undefined {
  const [last] = progress.toSorted(
    (a, b) => b.requested_at - a.requested_at || b.request.localeCompare(a.request),
  );
  return last;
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
