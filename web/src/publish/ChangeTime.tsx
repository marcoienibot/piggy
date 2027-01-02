import { type KeyboardEvent, type SubmitEvent, useState } from "react";
import { isManual } from "../channels/manual";
import type { Channels, NamedChannel } from "../channels/useChannels";
import { useOffline } from "../offline";
import { db } from "../sync/db";
import { inOrder, reschedule } from "../sync/mutations";
import type { useAction } from "../useAction";
import { labelFor } from "./PublishPanel";
import type { Progress } from "./progress";
import { useNextFree } from "./useNextFree";
import { type Choice, useWhen } from "./useWhen";
import { agreedTime, NextFreeChoice, TimeField, typedTime, WhenChoice } from "./WhenFields";

interface Props {
  id: string;
  /** What gets another time, as the user saw it when they began. */
  progress: Progress[];
  /** Where it goes. */
  channels: NamedChannel[];
  /** Also those that the post does not go to. */
  all: Channels;
  action: ReturnType<typeof useAction>;
  onClose: () => void;
}

/** Gives a post that waits for its time another one, or publishes it now. It stays scheduled all the while. */
export function ChangeTime(props: Props) {
  // The time that the post has already is not worth a suggestion.
  const next = useNextFree();
  // The focus goes to what is there at first.
  return next && <TimeForm {...props} next={next} />;
}

function TimeForm(props: Props & { next: NonNullable<ReturnType<typeof useNextFree>> }) {
  const { id, progress, channels, action, onClose, next } = props;
  const plan = useWhen(progress);
  const { busy, error, run, clearError } = action;
  // The plan also starts with "Now" if the old time has just passed, and nobody has chosen that.
  const [isNow, setIsNow] = useState(false);
  const isNext = plan.choice === "next";
  const isLater = !isNow && !isNext;
  const isReminder = progress.every(({ reminder }) => reminder);
  const isOffline = useOffline();

  function choose(choice: Choice, agreed?: number) {
    // It can be a question about the time that was chosen before.
    clearError();
    setIsNow(choice === "now");
    plan.choose(choice, agreed);
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const typed = isLater ? typedTime(plan) : null;
      await inOrder(async () => {
        const at = isNow ? null : (typed ?? (await agreedTime(plan, next)));
        if (progress.some(({ due_at }) => due_at !== at)) {
          await reschedule(db, id, progress, at);
        }
      });
      onClose();
    });
  }

  function cancel() {
    // It would be stored all the same.
    if (!busy) {
      onClose();
    }
  }

  function onKeyDown(event: KeyboardEvent) {
    if (event.key === "Escape") {
      cancel();
    } else if (event.key === "Enter") {
      const isOnChoice = event.target instanceof HTMLInputElement;
      // The first comes before anybody has read an answer. The second would publish the post without its button.
      if (event.repeat || (isNow && isOnChoice)) {
        event.preventDefault();
      }
    }
  }

  return (
    // The browser would say in its own words what is wrong with the time.
    <form
      ref={focusOnChoice}
      aria-label="Change time"
      noValidate
      onSubmit={submit}
      onKeyDown={onKeyDown}
    >
      <fieldset>
        <legend>When</legend>
        <WhenChoice isChosen={isNow} onChoose={() => choose("now")}>
          Now
        </WhenChoice>
        <NextFreeChoice {...{ plan, next }} onChoose={() => choose("next", next.due)} />
        <WhenChoice isChosen={isLater} onChoose={() => choose("later")}>
          Another time
        </WhenChoice>
      </fieldset>
      {isLater && <TimeField plan={plan} onChange={clearError} />}
      {isNow && isOffline && !channels.every(isManual) && (
        <p className="muted">
          You are offline, so Piggy publishes this when it can be reached.
          {progress.some(({ state }) => state === "pending") && " Until then, the old time counts."}{" "}
          If it takes more than 15 minutes, Piggy asks you again, and does not publish at the old
          time any more.
        </p>
      )}
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button
          type="submit"
          className="button"
          // So does the end of a double click.
          onClick={(event) => event.detail > 1 && event.preventDefault()}
          aria-busy={busy}
        >
          {isNow ? labelFor(false, isReminder, channels, props.all) : "Save"}
        </button>
        <button type="button" className="button secondary" onClick={cancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function focusOnChoice(form: HTMLFormElement | null) {
  form?.querySelector<HTMLElement>("input:checked")?.focus();
}
