import { type ReactNode, useId } from "react";
import { db } from "../sync/db";
import { WEEKS } from "./nextFree";
import { formatTime, now, timeZone, toLocalInput } from "./time";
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

export function TimeField({ plan, children }: { plan: Plan; children?: ReactNode }) {
  const id = useId();
  return (
    <div className="field">
      <label htmlFor={id}>Date and time</label>
      <input
        id={id}
        type="datetime-local"
        value={plan.time}
        min={toLocalInput(new Date())}
        onChange={({ currentTarget }) => plan.setTime(currentTarget.value)}
      />
      <p className="muted">In the time zone of this device: {timeZone()}.</p>
      {children}
    </div>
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
