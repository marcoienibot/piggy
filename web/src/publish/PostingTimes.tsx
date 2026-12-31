import { type FormEvent, useId, useRef, useState } from "react";
import { Icon } from "../Icon";
import { useNotify } from "../Notice";
import { db } from "../sync/db";
import { inOrder, removePostingTime, savePostingTimes, togglePostingDay } from "../sync/mutations";
import { formatClock, formatWeekday, weekdays } from "./time";
import { usePostingTimes } from "./useNextFree";

const WORKDAYS = [1, 2, 3, 4, 5];

/** When the user usually posts. `useNextFree` finds the next one that is free. */
export function PostingTimes() {
  const times = usePostingTimes();
  /** Those that were changed here stay in the list without any day, so that the user can choose another one. */
  const [changed, setChanged] = useState<string[]>([]);
  const [time, setTime] = useState("09:00");
  const [error, setError] = useState("");
  const [news, setNews] = useState("");
  const notify = useNotify();
  const addButton = useRef<HTMLButtonElement>(null);
  const timeId = useId();
  if (!times) {
    return null;
  }

  async function finish(change: Promise<unknown>, news = "") {
    setError("");
    setNews("");
    try {
      await change;
      setNews(news);
    } catch (error) {
      setError(`This browser could not store it. (${error})`);
    }
  }

  function add(event: FormEvent) {
    event.preventDefault();
    if (!time) {
      setError("Enter a time.");
    } else if (times?.[time]) {
      setError(`${formatClock(time)} is in the list already.`);
    } else {
      finish(
        inOrder(() => savePostingTimes(db, { add: { [time]: WORKDAYS } })),
        `${formatClock(time)} added, from Monday to Friday`,
      );
    }
  }

  function keep(time: string) {
    setChanged((changed) => [...changed, time]);
  }

  function toggle(time: string, day: number) {
    keep(time);
    finish(inOrder(() => togglePostingDay(db, time, day)));
  }

  function remove(button: HTMLButtonElement, time: string) {
    // The button goes away, and the focus must not get lost with it.
    const row = button.closest("li");
    const other = (row?.nextElementSibling ?? row?.previousElementSibling)?.querySelector("button");
    (other ?? addButton.current)?.focus();
    setChanged((changed) => changed.filter((other) => other !== time));
    // Not the days that the page shows, because the last tap on one may still wait to be stored.
    const removal = inOrder(() => removePostingTime(db, time));
    finish(removal);
    notify({
      text: `${formatClock(time)} removed`,
      undo: async () => {
        const days = await removal;
        await inOrder(() => savePostingTimes(db, { add: { [time]: days } }));
        keep(time);
      },
    });
  }

  const shown = [...new Set([...Object.keys(times), ...changed])].sort();
  return (
    <section className="panel">
      <h2>Posting times</h2>
      <p>
        Add the times at which you usually post. When you publish something, Piggy offers the next
        one that no other post has.
      </p>
      {shown.length > 0 && (
        <ul className="posting-times">
          {shown.map((time) => (
            <li key={time}>
              <Days time={time} days={times[time] ?? []} onToggle={(day) => toggle(time, day)} />
              <button
                type="button"
                className="icon-button"
                aria-label={`Remove ${formatClock(time)}`}
                onClick={({ currentTarget }) => remove(currentTarget, time)}
              >
                <Icon path="M6 6l12 12M18 6 6 18" />
              </button>
            </li>
          ))}
        </ul>
      )}
      <form className="add-time" onSubmit={add}>
        <div className="field">
          <label htmlFor={timeId}>New time</label>
          <div className="actions">
            <input
              id={timeId}
              type="time"
              value={time}
              onChange={({ currentTarget }) => setTime(currentTarget.value)}
            />
            <button ref={addButton} type="submit" className="button secondary">
              Add
            </button>
          </div>
          <p className="muted">
            It starts with Monday to Friday. The times are those of the device that you publish
            from.
          </p>
        </div>
      </form>
      <p role="alert" className="error">
        {error}
      </p>
      <p role="status" className="visually-hidden">
        {news}
      </p>
    </section>
  );
}

function Days(props: { time: string; days: number[]; onToggle: (day: number) => void }) {
  const { time, days, onToggle } = props;
  return (
    <fieldset>
      <legend>{formatClock(time)}</legend>
      <div className="days">
        {weekdays().map((day) => (
          <label key={day} className="chip">
            <input
              type="checkbox"
              aria-label={formatWeekday(day, "long")}
              checked={days.includes(day)}
              onChange={() => onToggle(day)}
            />
            {formatWeekday(day, "short")}
          </label>
        ))}
      </div>
      <p role="status" className="muted">
        {days.length === 0 && "Choose a day. Without one, this time is gone when you leave."}
      </p>
    </fieldset>
  );
}
