import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { App } from "../App";
import { db, getRow, POSTING_TIMES, view } from "../sync/db";
import { inOrder, savePostingTimes } from "../sync/mutations";
import { closeBrowser, fetchMock, openBrowser, rememberSignedIn, session } from "../testing";
import { formatClock } from "./time";

beforeEach(() => {
  openBrowser();
  rememberSignedIn();
  fetchMock.mockImplementation(async () => session("signed_in"));
});
afterEach(closeBrowser);

async function openSettings() {
  history.replaceState(null, "", "/settings/general");
  render(<App />);
  await screen.findByRole("heading", { name: "Posting times" });
}

/** In the language of this computer, but not with the code that is tested here. */
const weekdayOf = (date: string) =>
  new Date(`${date}T12:00`).toLocaleDateString(undefined, { weekday: "long" });
const MONDAY = weekdayOf("2026-06-01");
const TUESDAY = weekdayOf("2026-06-02");
const FRIDAY = weekdayOf("2026-06-05");
const SATURDAY = weekdayOf("2026-06-06");
const SUNDAY = weekdayOf("2026-06-07");

const press = async (name: string) => userEvent.click(await screen.findByRole("button", { name }));
const dayOf = async (time: string, name: string) =>
  within(await screen.findByRole("group", { name: formatClock(time) })).getByRole<HTMLInputElement>(
    "checkbox",
    { name },
  );

async function stored() {
  await inOrder(async () => {});
  return view(await getRow(db, "posting_times", POSTING_TIMES))?.times;
}

test("a time from Monday to Friday takes one tap, and its days can be changed", async () => {
  await openSettings();
  await press("Add");
  expect((await dayOf("09:00", FRIDAY)).checked).toBe(true);
  expect((await dayOf("09:00", SATURDAY)).checked).toBe(false);
  expect(await stored()).toEqual({ "09:00": [1, 2, 3, 4, 5] });
  await userEvent.click(await dayOf("09:00", SUNDAY));
  await userEvent.click(await dayOf("09:00", MONDAY));
  expect(await stored()).toEqual({ "09:00": [2, 3, 4, 5, 7] });

  await press("Add");
  await screen.findByText(`${formatClock("09:00")} is in the list already.`);
  const field = screen.getByLabelText("New time");
  await userEvent.clear(field);
  await press("Add");
  await screen.findByText("Enter a time.");
  await userEvent.type(field, "18:30");
  await press("Add");
  await dayOf("18:30", MONDAY);
  expect(Object.keys((await stored()) ?? {})).toEqual(["09:00", "18:30"]);
});

test("the last day of a time can be exchanged for another one", async () => {
  await savePostingTimes(db, { add: { "09:00": [1] } });
  await openSettings();
  await userEvent.click(await dayOf("09:00", MONDAY));
  await screen.findByText(/^Choose a day/);
  expect(await stored()).toEqual({});
  await userEvent.click(await dayOf("09:00", TUESDAY));
  await vi.waitFor(() => expect(screen.queryByText(/^Choose a day/)).toBeNull());
  expect(await stored()).toEqual({ "09:00": [2] });
});

test("a time is removed and brought back, without what another device did to it", async () => {
  await savePostingTimes(db, { add: { "09:00": [1, 2], "18:30": [6] } });
  await openSettings();
  await press(`Remove ${formatClock("09:00")}`);
  await vi.waitFor(() => expect(screen.queryByText(formatClock("09:00"))).toBeNull());
  const other = screen.getByRole("button", { name: `Remove ${formatClock("18:30")}` });
  expect(document.activeElement).toBe(other);
  const last = (await db.outbox.toArray()).at(-1)?.change;
  expect(last).toMatchObject({ remove: { "09:00": [1, 2, 3, 4, 5, 6, 7] } });
  await act(() => savePostingTimes(db, { add: { "09:00": [7] } }));
  await press("Undo");
  await vi.waitFor(async () =>
    expect(await stored()).toEqual({ "09:00": [1, 2, 7], "18:30": [6] }),
  );

  await press(`Remove ${formatClock("18:30")}`);
  await vi.waitFor(() => expect(screen.queryByText(formatClock("18:30"))).toBeNull());
  await press(`Remove ${formatClock("09:00")}`);
  expect(document.activeElement?.textContent).toBe("Add");
  expect(await stored()).toEqual({});
});

/** Like a device that is slow: nothing is stored before the call of the function that this returns. */
function pause() {
  let release = () => {};
  const gate = new Promise<void>((resolve) => (release = resolve));
  inOrder(() => gate);
  onTestFinished(release);
  return release;
}

test("the second of two quick taps on a day undoes the first", async () => {
  await savePostingTimes(db, { add: { "09:00": [1] } });
  await openSettings();
  const [monday, saturday] = [await dayOf("09:00", MONDAY), await dayOf("09:00", SATURDAY)];
  const release = pause();
  for (const day of [saturday, saturday, monday, monday, monday]) {
    await userEvent.click(day);
  }
  await userEvent.click(await dayOf("09:00", SUNDAY));
  release();
  expect(await stored()).toEqual({ "09:00": [7] });
  await vi.waitFor(() => expect([monday.checked, saturday.checked]).toEqual([false, false]));
});

test("a removal takes the day with it that was chosen right before, and the undo too", async () => {
  await savePostingTimes(db, { add: { "09:00": [1] } });
  await openSettings();
  const saturday = await dayOf("09:00", SATURDAY);
  const release = pause();
  await userEvent.click(saturday);
  await press(`Remove ${formatClock("09:00")}`);
  release();
  await vi.waitFor(() => expect(screen.queryByText(formatClock("09:00"))).toBeNull());
  expect(await stored()).toEqual({});
  await press("Undo");
  await vi.waitFor(async () => expect(await stored()).toEqual({ "09:00": [1, 6] }));
});

test("a time without days comes back as it was", async () => {
  await savePostingTimes(db, { add: { "09:00": [1] } });
  await openSettings();
  await userEvent.click(await dayOf("09:00", MONDAY));
  await screen.findByText(/^Choose a day/);
  await press(`Remove ${formatClock("09:00")}`);
  await vi.waitFor(() => expect(screen.queryByText(/^Choose a day/)).toBeNull());
  await press("Undo");
  await screen.findByText(/^Choose a day/);
  expect(await stored()).toEqual({});
});

test("the week starts on the day on which it starts for the user", async () => {
  await savePostingTimes(db, { add: { "09:00": [7] } });
  const starts = async (firstDay: number) => {
    vi.spyOn(Intl.Locale.prototype, "getWeekInfo").mockReturnValue({ firstDay, weekend: [6, 7] });
    await openSettings();
    const days = within(await screen.findByRole("group", { name: formatClock("09:00") }));
    return days
      .getAllByRole<HTMLInputElement>("checkbox")
      .map((day) => [day.getAttribute("aria-label"), day.checked]);
  };
  const sunday = await starts(7);
  expect(sunday[0]).toEqual([SUNDAY, true]);
  expect(sunday[1]).toEqual([MONDAY, false]);
  await closeBrowser();
  openBrowser();
  rememberSignedIn();
  await savePostingTimes(db, { add: { "09:00": [7] } });
  const monday = await starts(1);
  expect(monday[0]).toEqual([MONDAY, false]);
  expect(monday[6]).toEqual([SUNDAY, true]);
});
