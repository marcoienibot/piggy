import { type ReactNode, useId } from "react";
import { db } from "../sync/db";
import { WEEKS } from "./nextFree";
import { offeredTimes, timeOf } from "./offeredTimes";
import { formatTime, now, timeZone, toLocalInput, useNow } from "./time";
import { loadNextFree, type useNextFree } from "./useNextFree";
import type { useWhen } from "./useWhen";

type Plan = ReturnType<typeof useWhen>;
type Next = ReturnType<typeof useNextFree>;

/** One of the answers to "When". */
export function WhenChoice(props: {
  isChosen: boolean;
  onChoose: () => void;
  children: ReactNode;
}) {
  const { isChosen, onChoose, children } = props;
  return (
    <label className="check">
      <input type="radio" name="when" checked={isChosen} onChange={onChoose} />
      {children}
    </label>
  );
}

/** It stays if another device has removed the last posting time. */
export function NextFreeChoice(props: { plan: Plan; next: Next; onChoose: () => void }) {
  const { plan, next, onChoose } = props;
  const isChosen = plan.choice === "next";
  if (!next?.hasTimes && !isChosen) {
    return null;
  }
  return (
    <WhenChoice isChosen={isChosen} onChoose={onChoose}>
      Next free time
      {next && `: ${next.due ? formatTime(next.due) : `none in the next ${WEEKS} weeks`}`}
    </WhenChoice>
  );
}

/** `onChange` is for what the page says about the time that was there before. */
export function TimeField({ plan, onChange }: { plan: Plan; onChange: () => void }) {
  const id = useId();
  const offered = offeredTimes(useNow());

  function change(time: string) {
    onChange();
    plan.setTime(time);
  }

  return (
    <>
      <div className="field time-field">
        <label htmlFor={id}>Date and time</label>
        <input
          id={id}
          type="datetime-local"
          value={plan.time}
          min={toLocalInput(new Date())}
          onChange={({ currentTarget }) => change(currentTarget.value)}
        />
        <p className="muted">In the time zone of this device: {timeZone()}.</p>
      </div>
      <div className="chips offered-times">
        {offered.map((one) => (
          <button
            key={one.label}
            type="button"
            className="button secondary"
            onClick={() => change(toLocalInput(new Date(timeOf(one, now()) * 1000)))}
          >
            {one.label}
          </button>
        ))}
      </div>
    </>
  );
}

/** What the field stands for, in Unix seconds. */
export function typedTime({ time, due }: Plan) {
  const date = due ? new Date(due * 1000) : new Date(time);
  const seconds = Math.floor(date.getTime() / 1000);
  if (!(seconds > now())) {
    throw new Error("Choose a time in the future.");
  }
  // Only what somebody types can be a time that does not exist.
  if (!due && toLocalInput(date) !== time) {
    throw new Error("The clocks change on that day, and this time is skipped. Choose another one.");
  }
  return seconds;
}

/**
 * The next free time that the user has chosen, if the page still shows it and it is still the next free one. `post` is as
 * in `useNextFree`.
 */
export async function agreedTime(plan: Plan, next: Next, post?: string) {
  const free = await loadNextFree(db, post);
  if (free === undefined) {
    throw new Error("None of your posting times is free. Choose another time.");
  }
  if (free !== plan.agreed || free !== next?.due) {
    plan.agree(free);
    throw new Error(
      `The next free time is now ${formatTime(free)}. Press the button again if that is fine.`,
    );
  }
  return free;
}
