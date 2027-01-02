// @vitest-environment node
import { afterEach, expect, test, vi } from "vitest";
import { offeredTimes, timeOf } from "./offeredTimes";
import { dayOf, formatDay, formatTime, formatTimeOfDay, toLocalInput } from "./time";

afterEach(() => vi.unstubAllEnvs());

const inSeconds = (time: string) => new Date(time).getTime() / 1000;
/** As the field shows them. */
const timesAt = (now: number) =>
  offeredTimes(now).map(({ time }) => toLocalInput(new Date(time * 1000)));

test.each([
  [
    "a Thursday",
    "2026-12-31T10:20:59",
    ["2026-12-31T11:20", "2027-01-01T09:00", "2027-01-04T09:00"],
  ],
  ["a Saturday", "2027-01-02T23:30", ["2027-01-03T00:30", "2027-01-03T09:00", "2027-01-04T09:00"]],
  ["a Sunday", "2027-01-03T10:20", ["2027-01-03T11:20", "2027-01-04T09:00"]],
  ["a Monday", "2027-01-04T00:00", ["2027-01-04T01:00", "2027-01-05T09:00", "2027-01-11T09:00"]],
])("offers an hour, tomorrow and next Monday on %s", (_, now, times) => {
  vi.stubEnv("TZ", "Europe/Berlin");
  expect(timesAt(inSeconds(now))).toEqual(times);
});

test("the labels name the day", () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  const now = inSeconds("2027-01-04T10:20");
  const [tomorrow, monday] = [inSeconds("2027-01-05T09:00"), inSeconds("2027-01-11T09:00")];
  expect(offeredTimes(now).map(({ label }) => label)).toEqual([
    "In an hour",
    // In the language of this computer, such as "Tomorrow, 9:00 AM" and "Mon, Jan 11, 9:00 AM".
    `${formatDay(dayOf(tomorrow), dayOf(now))}, ${formatTimeOfDay(tomorrow)}`,
    formatTime(monday),
  ]);
});

test.each([
  // At 1:30 before the clocks go forward, there is no 2:30.
  ["Europe/Berlin", "2027-03-28T00:30Z", "2027-03-28T03:30"],
  // The clocks show 1:30 twice, and this is an hour before the first one.
  ["America/New_York", "2027-11-07T04:30Z", "2027-11-07T01:30"],
  ["America/New_York", "2027-11-07T05:30Z", undefined],
  ["America/New_York", "2027-11-07T06:30Z", "2027-11-07T02:30"],
])("an hour in %s after %s is %s", (timeZone, now, time) => {
  vi.stubEnv("TZ", timeZone);
  const offered = offeredTimes(inSeconds(now)).find(({ label }) => label === "In an hour");
  expect(offered && toLocalInput(new Date(offered.time * 1000))).toBe(time);
  expect(timesAt(inSeconds(now)).at(-1)).toMatch(/T09:00$/);
});

test("a label counts from the press, but a date stays the same", () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  const [hour, tomorrow, monday] = offeredTimes(inSeconds("2027-01-09T23:59"));
  const after = inSeconds("2027-01-10T00:01");
  const pressed = [hour, tomorrow, monday].map((one) => one && timeOf(one, after));
  const times = ["2027-01-10T01:01", "2027-01-11T09:00", "2027-01-11T09:00"];
  expect(pressed).toEqual(times.map(inSeconds));
});
