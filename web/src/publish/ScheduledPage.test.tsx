import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import {
  type Delivery,
  db,
  NO_CHANNELS,
  POSTING_TIMES,
  type Publish,
  type Row,
  rowsOf,
  type Times,
} from "../sync/db";
import { newId } from "../sync/ids";
import { reschedule, unschedule } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { channelLike, deliveryLike, receive } from "./testing";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);
afterEach(() => vi.unstubAllEnvs());

const EVERY_DAY = [1, 2, 3, 4, 5, 6, 7];

/** It is 8 in the morning of a Friday. The clock of the page only goes on with `goOn`. */
function atEight() {
  vi.useFakeTimers({
    toFake: ["Date", "setInterval", "clearInterval"],
    now: new Date(2027, 0, 1, 8),
  });
  onTestFinished(() => {
    vi.useRealTimers();
  });
}

async function goOn(date: Date) {
  await act(async () => {
    vi.setSystemTime(date);
    vi.advanceTimersByTime(15_000);
  });
}

const at = (day: number, hours: number, minutes = 0) =>
  new Date(2027, 0, day, hours, minutes).getTime() / 1000;

/** In the language of this computer, but not with the code that is tested here. */
const clock = (hours: number, minutes = 0) =>
  new Date(2027, 0, 1, hours, minutes).toLocaleTimeString(undefined, { timeStyle: "short" });
const withCapital = (name: string) => name.charAt(0).toLocaleUpperCase() + name.slice(1);
const date = (day: number, year?: number) =>
  withCapital(
    new Date(year ?? 2027, 0, day).toLocaleDateString(undefined, {
      weekday: "long",
      day: "numeric",
      month: "long",
      year: year ? "numeric" : undefined,
    }),
  );
const [TODAY, TOMORROW] = [0, 1].map((days) =>
  withCapital(new Intl.RelativeTimeFormat(undefined, { numeric: "auto" }).format(days, "day")),
);

const content = (text: string) => ({ segments: [{ id: newId(), text, media: [] }], settings: {} });

/** A post that waits for its time on some channels. */
async function schedule(text: string, due_at: number, ...channels: Partial<Delivery>[]) {
  const segments = [{ id: newId(), text, media_ids: [] }];
  const post = await receive("post", { segments, copies: [], deleted_at: null, ...NO_CHANNELS });
  const sent = { post, due_at, content: content(text) };
  const deliveries = channels.map((channel) => deliveryLike({ ...sent, ...channel }));
  for (const delivery of deliveries) {
    await receive("delivery", delivery);
  }
  return deliveries;
}

const setTimes = (times: Times) => receive("posting_times", { times }, POSTING_TIMES);

function show(path = "/scheduled") {
  history.replaceState(null, "", path);
  render(<App />);
}

/** What the page says about the days, line by line. */
function plan() {
  const region = screen.queryByRole("region", { name: "Scheduled" });
  const parts = region?.querySelectorAll("h2, .free-time, .post-card") ?? [];
  return [...parts].map((part) =>
    part.matches(".post-card")
      ? [...part.querySelectorAll("strong, .preview, .deliveries > li")]
          .map(({ textContent }) => textContent?.trim())
          .join(" | ")
      : part.textContent,
  );
}

const expectPlan = (...lines: unknown[]) => vi.waitFor(() => expect(plan()).toEqual(lines));
const free = (hours: number, minutes?: number) => `${clock(hours, minutes)} · Free`;

test("the posts are below the day on which they go out, and say what is not clear yet", async () => {
  atEight();
  const x = await receive("channel", channelLike({}));
  const mastodon = await receive("channel", channelLike({ platform: "mastodon" }));
  await schedule("Next year", new Date(2028, 0, 1, 9).getTime() / 1000, { channel: x });
  await schedule("Sunday", at(3, 9), { channel: x }, { channel: mastodon });
  // The first time of a post counts.
  await schedule("Twice", at(1, 23, 59), { channel: x }, { channel: mastodon, due_at: at(3, 9) });
  await schedule("Early", at(2, 0), { channel: x, reminder: true });
  await schedule("Kept", at(2, 9), { channel: x, state: "pending" });
  show();
  const later = new Date(2027, 0, 3, 9).toLocaleString(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "numeric",
    minute: "2-digit",
  });
  await expectPlan(
    TODAY,
    `${clock(23, 59)} | Twice | X (Acme) | Mastodon (Acme): Scheduled for ${later}`,
    TOMORROW,
    `${clock(0)} | Early | X (Acme): Reminder`,
    `${clock(9)} | Kept | X (Acme): Being scheduled`,
    date(3),
    `${clock(9)} | Sunday | X (Acme) and Mastodon (Acme)`,
    date(1, 2028),
    `${clock(9)} | Next year | X (Acme)`,
  );
  // Nobody has posting times here, and nothing else has to be between the title and the days.
  expect(screen.getAllByRole("heading").map(({ tagName }) => tagName)).toEqual([
    "H1",
    ...Array(4).fill("H2"),
  ]);
});

test("a post that is being moved is below its new day, and its old time is free", async () => {
  atEight();
  await setTimes({ "09:00": [5], "10:00": [6] });
  const mastodon = await receive(
    "channel",
    channelLike({ platform: "mastodon", service: "direct" }),
  );
  const kept = { channel: mastodon, state: "pending" } as const;
  await schedule("Other", at(2, 9), kept);
  const moved = await schedule("Moved", at(1, 9), kept);
  show();
  const other = `${clock(9)} | Other | Mastodon (Acme)`;
  const week = [date(8), free(9), date(9), free(10)];
  await expectPlan(
    ...[TODAY, `${clock(9)} | Moved | Mastodon (Acme)`],
    ...[TOMORROW, other, free(10)],
    ...week,
  );
  await act(() => reschedule(db, moved[0]?.post ?? "", moved, at(2, 10)));
  await expectPlan(
    ...[TODAY, free(9)],
    ...[TOMORROW, other, `${clock(10)} | Moved | Mastodon (Acme): Being moved to this time`],
    ...week,
  );
});

test("the free posting times are between the posts, and a search leaves them out", async () => {
  atEight();
  const channel = await receive("channel", channelLike({}));
  await setTimes({ "09:00": [5, 6], "17:30": [5] });
  await schedule("Bread", at(1, 12), { channel });
  await schedule("Cake", at(2, 9), { channel });
  // It did not go out, so its time is free.
  await schedule("Pie", at(1, 17, 30), { channel, state: "canceled" });
  show();
  const bread = `${clock(12)} | Bread | X (Acme)`;
  const cake = `${clock(9)} | Cake | X (Acme)`;
  // There are always some, also if they are more than a week away, and never only a part of a day.
  const nextFriday = [date(8), free(9), free(17, 30)];
  const all = [TODAY, free(9), bread, free(17, 30), TOMORROW, cake, ...nextFriday];
  await expectPlan(...all);
  // In a list of links, nobody hears the headings.
  const names = [`${TODAY}, ${free(9)}`, `${TODAY}, ${free(17, 30)}`, `${date(8)}, ${free(9)}`];
  for (const name of names) {
    screen.getByRole("link", { name: `${name}, new draft` });
  }

  const field = screen.getByRole("searchbox");
  fireEvent.change(field, { target: { value: "cake" } });
  await expectPlan(TOMORROW, cake);
  fireEvent.change(field, { target: { value: "" } });
  await expectPlan(...all);
});

const evening = () => screen.findAllByText(free(17, 30));

test("who comes back from a free time without a word is where they were", async () => {
  atEight();
  await receive("channel", channelLike({}));
  await setTimes({ "09:00": [5], "17:30": [5] });
  show();
  await screen.findByText(/^Nothing is scheduled/);
  await expectPlan(TODAY, free(9), free(17, 30), date(8), free(9), free(17, 30));
  await userEvent.click((await evening())[0] as HTMLElement);
  await screen.findByRole("heading", { level: 1, name: "Draft" });
  await screen.findByText(/^Choose a channel to schedule this for/);
  // No empty draft is stored.
  expect(await rowsOf(db, "post").count()).toBe(0);
  history.back();
  const [link] = await evening();
  await vi.waitFor(() => expect(document.activeElement).toBe(link));
});

test("a free time starts a draft for it, which keeps it until it is scheduled", async () => {
  atEight();
  const channel = await receive("channel", channelLike({}));
  await setTimes({ "09:00": [5], "17:30": [5] });
  show();
  await userEvent.click((await evening())[0] as HTMLElement);
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  const time = () => screen.findByLabelText<HTMLInputElement>("Date and time");
  expect((await time()).value).toBe("2027-01-01T17:30");
  // The browser loads the page again.
  cleanup();
  render(<App />);
  expect((await time()).value).toBe("2027-01-01T17:30");
  // It stays while the user thinks about it.
  await userEvent.click(screen.getByRole("radio", { name: "Now" }));
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  await userEvent.click(await screen.findByRole("button", { name: "Schedule for X" }));
  await screen.findByText(/^Waiting to be sent, for/);
  const changes = (await db.outbox.toArray()).map(({ change }) => change);
  expect(changes.filter(({ type }) => type === "publish")).toMatchObject([
    { at: at(1, 17, 30), deliveries: [{ channel }] } as Partial<Publish>,
  ]);

  await userEvent.click(screen.getByRole("link", { name: "Scheduled" }));
  await screen.findByRole("region", { name: "Waiting to be sent" });
  await expectPlan(TODAY, free(9), date(8), free(9), free(17, 30));
});

test("a draft goes out at exactly the time that it was started for", async () => {
  vi.stubEnv("TZ", "America/New_York");
  atEight();
  await receive("channel", channelLike({}));
  // The clocks show 1:30 twice on that day. This is the second time.
  const second = Date.parse("2027-11-07T06:30Z") / 1000;
  show(`/drafts/new?at=${second}`);
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Now" }));
  await userEvent.click(screen.getByRole("radio", { name: "Later" }));
  await userEvent.click(await screen.findByRole("button", { name: "Schedule for X" }));
  await screen.findByText(/^Waiting to be sent, for/);
  const changes = (await db.outbox.toArray()).map(({ change }) => change);
  expect(changes.find(({ type }) => type === "publish")).toMatchObject({ at: second });
});

/** The time of a draft in the time zone that the device has by now, such as "Fri, Jan 1, 9:00 AM". */
const inFull = (seconds: number) =>
  new Date(seconds * 1000).toLocaleString(undefined, {
    weekday: "short",
    day: "numeric",
    month: "short",
    hour: "numeric",
    minute: "2-digit",
  });

test("a draft without channels says its time until it has passed", async () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  atEight();
  await receive("channel", channelLike({}));
  const nine = at(1, 9);
  show(`/drafts/${newId()}?at=${nine}`);
  const hint = () => screen.queryByText(/^Choose a channel to/)?.textContent;
  const text = () => `Choose a channel to schedule this for ${inFull(nine)}.`;
  await vi.waitFor(() => expect(hint()).toBe(text()));
  // After this, nothing but the clock renders the hint again.
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  const before = hint();
  vi.stubEnv("TZ", "Asia/Tokyo");
  await act(async () => {
    vi.advanceTimersByTime(15_000);
  });
  expect(hint()).toBe(text());
  expect(hint()).not.toBe(before);
  await goOn(new Date(nine * 1000));
  expect(hint()).toBe("Choose a channel to publish this.");
});

test("the field follows the time zone of the device, but not with what the user typed", async () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  atEight();
  await receive("channel", channelLike({}));
  show(`/drafts/${newId()}`);
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
  const field = () => screen.getByLabelText<HTMLInputElement>("Date and time");
  expect(field().value).toBe("2027-01-01T09:00");
  const move = async (timeZone: string) => {
    vi.stubEnv("TZ", timeZone);
    await act(async () => {
      vi.advanceTimersByTime(15_000);
    });
    screen.getByText(`In the time zone of this device: ${timeZone.replace("_", " ")}.`);
  };
  await move("Asia/Tokyo");
  expect(field().value).toBe("2027-01-01T17:00");
  fireEvent.change(field(), { target: { value: "2027-01-02T10:00" } });
  await move("America/New_York");
  expect(field().value).toBe("2027-01-02T10:00");
});

test("a time that the page has shown goes out right after the time zone has changed", async () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  atEight();
  await receive("channel", channelLike({}));
  show(`/drafts/${newId()}`);
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  await userEvent.click(await screen.findByRole("radio", { name: "Later" }));
  const nine = at(1, 9);
  // The page does not know it yet.
  vi.stubEnv("TZ", "Asia/Tokyo");
  await userEvent.click(screen.getByRole("button", { name: "Schedule for X" }));
  await screen.findByText(/^Waiting to be sent, for/);
  const changes = (await db.outbox.toArray()).map(({ change }) => change);
  expect(changes.find(({ type }) => type === "publish")).toMatchObject({ at: nine });
});

test("the focus stays on a free time when the first post comes and the last one goes", async () => {
  atEight();
  const channel = await receive("channel", channelLike({}));
  await setTimes({ "09:00": [5], "17:30": [5] });
  show();
  await screen.findByText(/^Nothing is scheduled/);
  // There is nothing to search.
  expect(screen.queryByRole("searchbox")).toBeNull();
  const [link] = await evening();
  link?.focus();

  const [bread] = (await act(() => schedule("Bread", at(1, 9), { channel }))) as [Delivery];
  await screen.findByText("Bread");
  await screen.findByRole("searchbox");
  expect(screen.queryByText(/^Nothing is scheduled/)).toBeNull();
  expect(document.activeElement).toBe(link);
  await goOn(new Date(2027, 0, 1, 8, 1));
  const [row] = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  await act(() => receive("delivery", { ...bread, state: "canceled" }, row?.id));
  await screen.findByText(/^Nothing is scheduled/);
  expect(document.activeElement).toBe(link);
});

test("a search that is open shows no free time, also when the last post goes", async () => {
  atEight();
  const channel = await receive("channel", channelLike({}));
  await setTimes({ "09:00": [5] });
  const [rhubarb] = (await schedule("Rhubarb", at(1, 9), { channel })) as [Delivery];
  show("/scheduled?q=Rhubarb");
  await expectPlan(TODAY, `${clock(9)} | Rhubarb | X (Acme)`);
  const [row] = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
  await act(() => receive("delivery", { ...rhubarb, state: "canceled" }, row?.id));
  await screen.findByRole("heading", { name: "No scheduled posts found" });
  expect(plan()).toEqual([]);
  expect(screen.queryByText(/^Nothing is scheduled/)).toBeNull();

  await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
  await expectPlan(TODAY, free(9), date(8), free(9), date(15), free(9));
  expect(document.activeElement).toBe(screen.getByRole("searchbox"));
});

test("a time that has passed since the user chose it is refused, also after a reload", async () => {
  atEight();
  await receive("channel", channelLike({}));
  show(`/drafts/${newId()}?at=${at(1, 9)}`);
  await userEvent.type(await screen.findByRole("textbox", { name: "Text" }), "Hello");
  await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
  await screen.findByRole("button", { name: "Schedule for X" });
  vi.setSystemTime(new Date(2027, 0, 1, 10));
  for (const _ of ["open", "loaded again"]) {
    await userEvent.click(await screen.findByRole("button", { name: "Schedule for X" }));
    await screen.findByText("Choose a time in the future.");
    cleanup();
    render(<App />);
  }
  expect((await db.outbox.toArray()).some(({ change }) => change.type === "publish")).toBe(false);
});

test.each(["", "?at=", "?at=soon", "?at=-5", "?at=1e999", "?at=99999999999999999999"])(
  "an address with %s is a new draft like any other",
  async (search) => {
    await receive("channel", channelLike({}));
    show(`/drafts/new${search}`);
    await userEvent.click(await screen.findByRole("checkbox", { name: "X Acme" }));
    await screen.findByRole("button", { name: "Publish now on X" });
  },
);

test("the page goes on by itself", async () => {
  atEight();
  const channel = await receive("channel", channelLike({}));
  await setTimes({ "09:00": EVERY_DAY });
  await schedule("Bread", at(2, 12), { channel });
  const bread = `${clock(12)} | Bread | X (Acme)`;
  const days = (first: number, last: number) =>
    Array.from({ length: last - first + 1 }, (_, index) => [date(first + index), free(9)]).flat();
  show();
  await expectPlan(TODAY, free(9), TOMORROW, free(9), bread, ...days(3, 7));
  // A time passes.
  await goOn(new Date(2027, 0, 1, 9));
  await expectPlan(TOMORROW, free(9), bread, ...days(3, 7));
  // It is midnight.
  await goOn(new Date(2027, 0, 2));
  await expectPlan(TODAY, free(9), bread, TOMORROW, free(9), ...days(4, 8));

  // Another device schedules a post, and takes it back.
  const [cake] = await act(() => schedule("Cake", at(2, 9), { channel }));
  const line = `${clock(9)} | Cake | X (Acme)`;
  await expectPlan(TODAY, line, bread, TOMORROW, free(9), ...days(4, 8));
  await act(() => unschedule(db, cake?.post ?? "", [cake as Delivery]));
  const back = `${line}: Being taken back`;
  await expectPlan(TODAY, back, free(9), bread, TOMORROW, free(9), ...days(4, 8));

  // It is the turn of a post.
  await goOn(new Date(2027, 0, 2, 12));
  within(await screen.findByRole("region", { name: "Going out" })).getByText("Bread");
  await expectPlan(TOMORROW, free(9), ...days(4, 8));
});

test("the days are those of the time zone that the device has now", async () => {
  vi.stubEnv("TZ", "Europe/Berlin");
  atEight();
  const channel = await receive("channel", channelLike({}));
  await schedule("Bread", at(2, 3), { channel });
  show();
  await expectPlan(TOMORROW, `${clock(3)} | Bread | X (Acme)`);
  vi.stubEnv("TZ", "America/New_York");
  await act(async () => {
    vi.advanceTimersByTime(15_000);
  });
  await expectPlan(TODAY, `${clock(21)} | Bread | X (Acme)`);
});
