import type { KeyboardEvent, SubmitEvent } from "react";
import { db } from "../sync/db";
import { inOrder, reschedule } from "../sync/mutations";
import type { useAction } from "../useAction";
import type { Progress } from "./progress";
import { useNextFree } from "./useNextFree";
import { type Choice, useWhen } from "./useWhen";
import { agreedTime, NextFreeChoice, TimeField, typedTime, WhenChoice } from "./WhenFields";

interface Props {
  id: string;
  /** What gets another time, as the user saw it when they began. */
  progress: Progress[];
  action: ReturnType<typeof useAction>;
  onClose: () => void;
}

/** Gives a post that waits for its time another one. It stays scheduled all the while. */
export function ChangeTime(props: Props) {
  // The time that the post has already is not worth a suggestion.
  const next = useNextFree();
  // The focus goes to what is there at first.
  return next && <TimeForm {...props} next={next} />;
}

function TimeForm(props: Props & { next: NonNullable<ReturnType<typeof useNextFree>> }) {
  const { id, progress, action, onClose, next } = props;
  const plan = useWhen(progress);
  const { busy, error, run, clearError } = action;
  const isNext = plan.choice === "next";

  function choose(choice: Choice, agreed?: number) {
    // It can be a question about the time that was chosen before.
    clearError();
    plan.choose(choice, agreed);
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    run(async () => {
      const typed = isNext ? null : typedTime(plan);
      await inOrder(async () => {
        const at = typed ?? (await agreedTime(plan, next));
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
    } else if (event.key === "Enter" && event.repeat) {
      // It comes before anybody has read an answer.
      event.preventDefault();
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
      {(next.hasTimes || isNext) && (
        <fieldset>
          <legend>When</legend>
          <NextFreeChoice {...{ plan, next }} onChoose={() => choose("next", next.due)} />
          <WhenChoice isChosen={!isNext} onChoose={() => choose("later")}>
            Another time
          </WhenChoice>
        </fieldset>
      )}
      {!isNext && <TimeField plan={plan} onChange={clearError} />}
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
          Save
        </button>
        <button type="button" className="button secondary" onClick={cancel}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function focusOnChoice(form: HTMLFormElement | null) {
  form?.querySelector<HTMLElement>('input:checked, [type="datetime-local"]')?.focus();
}
