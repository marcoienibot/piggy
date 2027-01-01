import { useEffect, useState } from "react";

// In UTC, because a format keeps the time zone in which it was made, and to make one for each time would be slow.
const fields = {
  weekday: "short",
  day: "numeric",
  month: "short",
  hour: "numeric",
  minute: "2-digit",
  timeZone: "UTC",
} as const;
const formats = new Intl.DateTimeFormat(undefined, fields);
const formatsWithYear = new Intl.DateTimeFormat(undefined, { ...fields, year: "numeric" });

/** The time in UTC at which the clocks there show what they show here at `seconds`. */
function sameInUtc(seconds: number) {
  const date = new Date(seconds * 1000);
  return date.getTime() - date.getTimezoneOffset() * 60_000;
}

/** In the time zone that the device has now. `seconds` are Unix seconds, as everywhere on the wire. */
export function formatTime(seconds: number) {
  const isThisYear = new Date(seconds * 1000).getFullYear() === new Date().getFullYear();
  return (isThisYear ? formats : formatsWithYear).format(sameInUtc(seconds));
}

const clock = new Intl.DateTimeFormat(undefined, { timeStyle: "short", timeZone: "UTC" });

/** Writes a time on the clock, such as `09:00`, like the user does. */
export function formatClock(time: string) {
  return clock.format(new Date(`2024-01-01T${time}Z`));
}

/** A time without its day, such as "9:00 AM". */
export function formatTimeOfDay(seconds: number) {
  return clock.format(sameInUtc(seconds));
}

const DAY_MS = 86_400_000;

/** A number for the day that a time is on here. Each day has the next one, however many hours it has. */
export function dayOf(seconds: number) {
  return Math.floor(sameInUtc(seconds) / DAY_MS);
}

const nearDays = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });
const dayFields = { weekday: "long", day: "numeric", month: "long", timeZone: "UTC" } as const;
const days = new Intl.DateTimeFormat(undefined, dayFields);
const daysWithYear = new Intl.DateTimeFormat(undefined, { ...dayFields, year: "numeric" });

/** A heading such as "Today" or "Sunday, January 3". Both are numbers that `dayOf` gives. */
export function formatDay(day: number, today: number) {
  const ahead = day - today;
  const date = new Date(day * DAY_MS);
  const isThisYear = date.getUTCFullYear() === new Date(today * DAY_MS).getUTCFullYear();
  const name =
    ahead === 0 || ahead === 1
      ? nearDays.format(ahead, "day")
      : (isThisYear ? days : daysWithYear).format(date);
  // Many languages write the days of the week with a small letter.
  return name.replace(/^./u, (first) => first.toLocaleUpperCase());
}

const weekdayFormats = {
  short: new Intl.DateTimeFormat(undefined, { weekday: "short", timeZone: "UTC" }),
  long: new Intl.DateTimeFormat(undefined, { weekday: "long", timeZone: "UTC" }),
};

/** `day` goes from 1 for Monday to 7 for Sunday, like the first days of January 2024. */
export function formatWeekday(day: number, weekday: "short" | "long") {
  return weekdayFormats[weekday].format(Date.UTC(2024, 0, day));
}

const locale = new Intl.Locale(clock.resolvedOptions().locale);

/** The days in the order in which the week of the user has them. */
export function weekdays() {
  // Not every browser knows that.
  const first = locale.getWeekInfo?.().firstDay ?? 1;
  return Array.from({ length: 7 }, (_, index) => ((first - 1 + index) % 7) + 1);
}

const dates = new Intl.DateTimeFormat(undefined, { dateStyle: "medium" });

/** How long ago something was. Up to a day, so that midnight and time zones make no difference. */
export function formatAgo(seconds: number, now: number) {
  const minutes = Math.floor((now - seconds) / 60);
  if (minutes < 1) {
    // Also if the clock of this device is behind that of the server.
    return "just now";
  }
  if (minutes < 60) {
    return `${minutes} min ago`;
  }
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours} h ago` : dates.format(seconds * 1000);
}

export function timeZone() {
  return Intl.DateTimeFormat().resolvedOptions().timeZone.replaceAll("_", " ");
}

/** The value of a `datetime-local` field, which knows no time zone and means the one of the device. */
export function toLocalInput(date: Date) {
  const pad = (value: number) => String(value).padStart(2, "0");
  const day = [date.getFullYear(), pad(date.getMonth() + 1), pad(date.getDate())].join("-");
  return `${day}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

export const now = () => Math.floor(Date.now() / 1000);

/** The time in Unix seconds. It goes on while the page is open. */
export function useNow() {
  const [time, setTime] = useState(now);
  useEffect(() => {
    const timer = setInterval(() => setTime(now()), 15_000);
    return () => clearInterval(timer);
  }, []);
  return time;
}
