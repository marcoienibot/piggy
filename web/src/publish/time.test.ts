// @vitest-environment node
import { afterEach, expect, test, vi } from "vitest";
import { formatTime } from "./time";

afterEach(() => vi.unstubAllEnvs());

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
