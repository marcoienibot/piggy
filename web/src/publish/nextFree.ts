import type { Times } from "../sync/db";
import { isOpen, type Progress } from "./progress";
import { dayOf, toLocalInput } from "./time";

/** How far to look ahead. */
export const WEEKS = 52;

export const minuteOf = (seconds: number) => Math.floor(seconds / 60);

/** The minutes in which a post goes out. One that is being taken back does not keep its time. */
export function takenBy(progress: Progress[]) {
  const taken = progress.flatMap((one) =>
    isOpen(one) && !one.canceling && one.due_at !== null ? [minuteOf(one.due_at)] : [],
  );
  return new Set(taken);
}

/**
 * The posting times after `from` in a minute that is not `taken`, in their order. All times are Unix seconds. It goes
 * through the days of the calendar, because not every day has 24 hours.
 */
function* freeTimes(times: Times, taken: Set<number>, from: number) {
  const today = new Date(from * 1000);
  const [year, month, day] = [today.getFullYear(), today.getMonth(), today.getDate()];
  const inOrder = Object.entries(times).sort(([a], [b]) => a.localeCompare(b));
  for (let ahead = 0; ahead <= WEEKS * 7; ahead++) {
    for (const [time, days] of inOrder) {
      const [hours, minutes] = time.split(":").map(Number);
      // The first one, if the clocks repeat it.
      const date = new Date(year, month, day + ahead, hours, minutes);
      const seconds = date.getTime() / 1000;
      const isSkipped = !toLocalInput(date).endsWith(time);
      const isUsual = days.includes(date.getDay() || 7) && !isSkipped;
      if (isUsual && seconds > from && !taken.has(minuteOf(seconds))) {
        yield seconds;
      }
    }
  }
}

export function nextFree(times: Times, taken: Set<number>, from: number): number | undefined {
  const [first] = freeTimes(times, taken, from);
  return first;
}

/** Posting times come back each week, so more days would only show the same ones again. */
const DAYS = 7;
/** For somebody who posts once a week, or whose next days are full. */
const AT_LEAST = 3;

/** The free times to plan with, always a few. Of each day, it has all or none, because nobody could tell what is missing. */
export function freeSoon(times: Times, taken: Set<number>, from: number): number[] {
  const soon: number[] = [];
  let last = dayOf(from) + DAYS - 1;
  for (const time of freeTimes(times, taken, from)) {
    const day = dayOf(time);
    if (day > last && soon.length >= AT_LEAST) {
      break;
    }
    last = Math.max(last, day);
    soon.push(time);
  }
  return soon;
}
