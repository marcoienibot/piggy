// @vitest-environment node
import { afterEach, expect, test, vi } from "vitest";
import type { Times } from "../sync/db";
import { minuteOf, nextFree } from "./nextFree";

afterEach(() => vi.unstubAllEnvs());

const EVERY_DAY = [1, 2, 3, 4, 5, 6, 7];

/** The next `count` free times after `from`, as they are in UTC. */
function following(timeZone: string, times: Times, from: string, count: number) {
  vi.stubEnv("TZ", timeZone);
  const taken = new Set<number>();
  return Array.from({ length: count }, () => {
    const time = nextFree(times, taken, Date.parse(from) / 1000) ?? 0;
    taken.add(minuteOf(time));
    return new Date(time * 1000).toISOString().slice(0, 16);
  });
}

test("goes through the times of each day in order", () => {
  // The 5th is a Monday.
  const times = { "18:00": [1, 3], "09:00": [1, 2, 3, 4, 5] };
  expect(following("UTC", times, "2026-01-05T09:00Z", 5)).toEqual([
    "2026-01-05T18:00",
    "2026-01-06T09:00",
    "2026-01-07T09:00",
    "2026-01-07T18:00",
    "2026-01-08T09:00",
  ]);
});

test("a time on a single day of the week comes back a week later", () => {
  const sundays = ["2026-01-11T09:00", "2026-01-18T09:00", "2026-01-25T09:00"];
  expect(following("UTC", { "09:00": [7] }, "2026-01-04T09:00Z", 3)).toEqual(sundays);
});

test("the days are those of the device", () => {
  // In New York, it is still Sunday.
  const from = "2026-01-05T03:00Z";
  expect(following("America/New_York", { "23:00": [7] }, from, 1)).toEqual(["2026-01-05T04:00"]);
  expect(following("Europe/Berlin", { "23:00": [7] }, from, 1)).toEqual(["2026-01-11T22:00"]);
});

test("nine o'clock stays nine o'clock when the clocks change", () => {
  const times = { "09:00": EVERY_DAY };
  const days = (timeZone: string, from: string) => following(timeZone, times, from, 3);
  expect(days("Europe/Berlin", "2026-03-27T23:30Z")).toEqual([
    "2026-03-28T08:00",
    "2026-03-29T07:00",
    "2026-03-30T07:00",
  ]);
  // One hour before midnight on the day that has 25 hours.
  expect(days("Europe/Berlin", "2026-10-25T22:00Z")[0]).toBe("2026-10-26T08:00");
  expect(days("America/New_York", "2026-03-07T06:00Z")).toEqual([
    "2026-03-07T14:00",
    "2026-03-08T13:00",
    "2026-03-09T13:00",
  ]);
  expect(days("America/New_York", "2026-10-31T06:00Z")).toEqual([
    "2026-10-31T13:00",
    "2026-11-01T14:00",
    "2026-11-02T14:00",
  ]);
});

test("a time that the clocks skip is not offered on that day", () => {
  const berlin = following("Europe/Berlin", { "02:30": EVERY_DAY }, "2026-03-28T12:00Z", 1);
  expect(berlin).toEqual(["2026-03-30T00:30"]);
  const times = { "02:30": EVERY_DAY, "03:30": EVERY_DAY };
  expect(following("America/New_York", times, "2026-03-08T05:00Z", 2)).toEqual([
    "2026-03-08T07:30",
    "2026-03-09T06:30",
  ]);
});

test("a time that the clocks repeat is used once", () => {
  const berlin = { "02:30": EVERY_DAY };
  const [first, second] = ["2026-10-25T00:30", "2026-10-26T01:30"];
  expect(following("Europe/Berlin", berlin, "2026-10-24T12:00Z", 2)).toEqual([first, second]);
  // Between the two.
  expect(following("Europe/Berlin", berlin, "2026-10-25T00:45Z", 1)).toEqual([second]);
  const newYork = following("America/New_York", { "01:30": [7] }, "2026-11-01T04:00Z", 2);
  expect(newYork).toEqual(["2026-11-01T05:30", "2026-11-08T06:30"]);
});

test("looks a year ahead, and not further", () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  const from = Date.parse("2026-01-05T12:00Z") / 1000;
  const taken = new Set<number>();
  for (let week = 0; week < 52; week++) {
    const time = nextFree({ "09:00": [1] }, taken, from);
    expect(time).toBeDefined();
    taken.add(minuteOf(time ?? 0));
  }
  expect(nextFree({ "09:00": [1] }, taken, from)).toBeUndefined();
  expect(nextFree({}, new Set(), from)).toBeUndefined();
});
