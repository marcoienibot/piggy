// @vitest-environment node
import { afterEach, expect, test, vi } from "vitest";
import { dayOf, formatDay, formatTime, formatTimeOfDay } from "./time";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

test.each([
  ["Europe/Berlin", "2020-01-06T08:00Z"],
  ["Europe/Berlin", "2020-07-06T07:00Z"],
  ["America/New_York", "2020-01-06T08:00Z"],
  ["America/Los_Angeles", "2020-07-06T07:00Z"],
  ["Asia/Kolkata", "2020-01-06T08:00Z"],
  // It is another day there, and another year.
  ["Pacific/Auckland", "2019-12-31T12:00Z"],
])("a time follows the device to %s, also while the page is open: %s", (timeZone, time) => {
  // In the language of this computer, such as "Mon, Jan 6, 2020, 9:00 AM".
  const there = new Intl.DateTimeFormat(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
    timeZone,
  });
  vi.stubEnv("TZ", timeZone);
  expect(formatTime(Date.parse(time) / 1000)).toBe(there.format(Date.parse(time)));
});

const withCapital = (name: string) => name.charAt(0).toLocaleUpperCase() + name.slice(1);
/** In the language of this computer, such as "Sunday, January 3". */
const written = (date: string, year?: "numeric") =>
  withCapital(
    new Date(`${date}T12:00Z`).toLocaleDateString(undefined, {
      weekday: "long",
      day: "numeric",
      month: "long",
      year,
      timeZone: "UTC",
    }),
  );
const near = new Intl.RelativeTimeFormat(undefined, { numeric: "auto" });

test.each([
  ["Europe/Berlin", "2026-12-30T12:00", "2026-12-31T23:59", "2027-01-01T00:00"],
  // These days have 23 and 25 hours.
  ["Europe/Berlin", "2026-03-28T00:00", "2026-03-29T23:59", "2026-03-30T00:00"],
  ["Europe/Berlin", "2026-10-24T23:59", "2026-10-25T00:00", "2026-10-26T00:00"],
  ["America/New_York", "2026-10-31T00:30", "2026-11-01T23:59", "2026-11-02T00:00"],
  ["Pacific/Auckland", "2026-04-04T09:00", "2026-04-05T23:59", "2026-04-06T00:00"],
])("in %s, a day goes from midnight to midnight: %s", (timeZone, now, tomorrow, after) => {
  vi.stubEnv("TZ", timeZone);
  const day = (time: string) => dayOf(new Date(time).getTime() / 1000);
  const name = (time: string) => formatDay(day(time), day(now));
  expect(name(now)).toBe(withCapital(near.format(0, "day")));
  expect(name(tomorrow)).toBe(withCapital(near.format(1, "day")));
  const date = after.slice(0, 10);
  const isOtherYear = date.slice(0, 4) !== now.slice(0, 4);
  expect(name(after)).toBe(written(date, isOtherYear ? "numeric" : undefined));
});

test("the time of a day is that of the clocks here", () => {
  vi.stubEnv("TZ", "Asia/Kolkata");
  const time = Date.parse("2026-01-05T03:30Z") / 1000;
  const nine = new Intl.DateTimeFormat(undefined, { timeStyle: "short", timeZone: "UTC" });
  expect(formatTimeOfDay(time)).toBe(nine.format(Date.parse("2026-01-05T09:00Z")));
});

test("every heading starts with a capital, also where the days of the week do not", async () => {
  // A browser in Italian.
  class DateTimeFormat extends Intl.DateTimeFormat {
    constructor(_: undefined, options: Intl.DateTimeFormatOptions) {
      super("it", options);
    }
  }
  class RelativeTimeFormat extends Intl.RelativeTimeFormat {
    constructor(_: undefined, options: Intl.RelativeTimeFormatOptions) {
      super("it", options);
    }
  }
  const { Locale } = Intl;
  vi.stubGlobal("Intl", { Locale, DateTimeFormat, RelativeTimeFormat });
  vi.resetModules();
  const italian = await import("./time");
  const friday = Date.UTC(2027, 0, 1) / 86_400_000;
  const names = [0, 1, 3, 365].map((days) => italian.formatDay(friday + days, friday));
  expect(names).toEqual(["Oggi", "Domani", "Lunedì 4 gennaio", "Sabato 1 gennaio 2028"]);
});
