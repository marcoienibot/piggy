import { dayOf, formatDay, formatTime, formatTimeOfDay, toLocalInput } from "./time";

interface OfferedTime {
  label: string;
  /** Unix seconds, on a full minute, because the field has no seconds. */
  time: number;
}

/**
 * What one press fills in at `now`: in an hour, tomorrow at 9:00, and next Monday at 9:00. On a Monday, that is a week away,
 * so the label has the date. On a Sunday, it is tomorrow.
 */
export function offeredTimes(now: number): OfferedTime[] {
  const date = new Date(now * 1000);
  const [year, month, day] = [date.getFullYear(), date.getMonth(), date.getDate()];
  const nineIn = (days: number) => new Date(year, month, day + days, 9).getTime() / 1000;
  const [tomorrow, toMonday] = [nineIn(1), ((7 - date.getDay()) % 7) + 1];
  const offered = [
    {
      label: `${formatDay(dayOf(tomorrow), dayOf(now))}, ${formatTimeOfDay(tomorrow)}`,
      time: tomorrow,
    },
  ];
  if (toMonday > 1) {
    const monday = nineIn(toMonday);
    offered.push({ label: formatTime(monday), time: monday });
  }
  const hour = Math.floor(now / 60) * 60 + 3600;
  // When the clocks repeat an hour, the field means the first one, which has passed.
  const isClear = new Date(toLocalInput(new Date(hour * 1000))).getTime() === hour * 1000;
  return isClear ? [{ label: "In an hour", time: hour }, ...offered] : offered;
}

/** What a label stands for at `now`, which can be after midnight. A date that is not offered any more stays the same. */
export function timeOf({ label, time }: OfferedTime, now: number) {
  return offeredTimes(now).find((offered) => offered.label === label)?.time ?? time;
}
