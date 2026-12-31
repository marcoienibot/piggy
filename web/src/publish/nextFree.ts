import type { Times } from "../sync/db";
import { toLocalInput } from "./time";

/** How far to look ahead. */
export const WEEKS = 52;

export const minuteOf = (seconds: number) => Math.floor(seconds / 60);

/**
 * The first posting time after `from` in a minute that is not `taken`. Both times are Unix seconds. It goes through the
 * days of the calendar, because not every day has 24 hours.
 */
export function nextFree(times: Times, taken: Set<number>, from: number): number | undefined {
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
        return seconds;
      }
    }
  }
}
