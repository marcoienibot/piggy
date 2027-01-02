import { Fragment, useEffect, useRef } from "react";
import type { Fit } from "../drafts/fit";
import { IconButton } from "../IconButton";
import { apply, type Edit, follow, inverse, shift, touchesSpecial } from "./edits";
import { tooLong } from "./limit";

export interface Result {
  /** How many edits the user accepted. */
  accepted: number;
  /** The text after the last decision. */
  from: string;
  /** The edits that bring the old one back. */
  undo: Edit[];
}

export interface OpenReview extends Result {
  /** Those that the user still has to decide about, for the text `from`. */
  edits: Edit[];
  /** The one that is shown. It can be one too many after a decision. */
  position: number;
}

interface Props {
  text: string;
  open: OpenReview;
  measure?: (text: string) => Fit | undefined;
  onText: (text: string) => void;
  onChange: (open: OpenReview) => void;
  onEnd: (result: Result) => void;
}

/** The user can go on writing during the review. Their newer words win against an edit. */
export function followedReview(open: OpenReview, text: string): OpenReview {
  return {
    ...open,
    from: text,
    edits: follow(open.edits, open.from, text),
    undo: follow(open.undo, open.from, text),
    // The same edit as before, or the next one if it is gone.
    position: follow(open.edits.slice(0, open.position), open.from, text).length,
  };
}

/** Brings the edit that the buttons are about into view, above them, and a new review as a whole. `section` has both. */
export function showEdit(section?: HTMLElement | null, isNew = false) {
  const height = section?.querySelector<HTMLElement>(".decision")?.offsetHeight ?? 0;
  section?.style.setProperty("--decision", `${height}px`);
  if (isNew) {
    // Not later, when that could move the buttons away from the mouse.
    section?.querySelector(".suggestions")?.scrollIntoView?.({ block: "nearest" });
  }
  // Last, because there can be too little room for the whole text.
  section?.querySelector(".current")?.scrollIntoView?.({ block: "nearest" });
}

/** Shows edits in the text that they change, and asks about each of them. */
export function Review({ text, open, measure, onText, onChange, onEnd }: Props) {
  const { edits } = open;
  const index = Math.min(open.position, edits.length - 1);
  const edit = edits[index];

  const marks = useRef<HTMLDivElement>(null);
  const isMoving = useRef(false);
  useEffect(() => {
    // Only after the user pressed a button here, because they can be writing somewhere else.
    if (isMoving.current) {
      isMoving.current = false;
      showEdit(marks.current?.parentElement);
    }
  });

  function select(index: number) {
    isMoving.current = true;
    onChange({ ...open, position: index });
  }

  function decide(decided: Edit[], accept: boolean) {
    isMoving.current = true;
    const accepted = accept ? decided : [];
    const rest = edits.filter((edit) => !decided.includes(edit));
    const next = {
      ...open,
      from: apply(text, accepted),
      edits: shift(rest, accepted),
      undo: [...shift(open.undo, accepted), ...inverse(accepted)].sort((a, b) => a.at - b.at),
      accepted: open.accepted + accepted.length,
    };
    if (accept) {
      onText(next.from);
    }
    if (rest.length === 0) {
      onEnd(next);
    } else {
      onChange(next);
    }
  }

  if (!edit) {
    return (
      <>
        <p>You changed these words yourself, so no suggestion is left.</p>
        <button type="button" className="button secondary" onClick={() => onEnd(open)}>
          Close
        </button>
      </>
    );
  }
  const problem = tooLong(measure?.(apply(text, edits)));
  let at = 0;
  return (
    <>
      <div ref={marks} className="suggestions" dir="auto">
        {edits.map((edit, i) => {
          const before = text.slice(at, edit.at);
          at = edit.at + edit.removed.length;
          return (
            <Fragment key={edit.at}>
              {before}
              {/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: the buttons below do the same */}
              <span className={i === index ? "edit current" : "edit"} onClick={() => select(i)}>
                {edit.removed && <del>{visible(edit.removed, edit)}</del>}
                {edit.added && <ins>{visible(edit.added, edit)}</ins>}
              </span>
            </Fragment>
          );
        })}
        {text.slice(at)}
      </div>
      <div className="decision">
        <div role="status">
          <p>
            Edit {index + 1} of {edits.length}: {describe(edit, text)}
          </p>
          {edits.some(touchesSpecial) && (
            <p className="error">
              {touchesSpecial(edit) ? "This" : "Another edit"} changes a link, a mention or a
              hashtag.
            </p>
          )}
        </div>
        <p role="status" className="error">
          {problem}
        </p>
        {edits.length > 1 && (
          <div className="choices">
            <IconButton
              icon="M15 5l-7 7 7 7"
              label="Previous edit"
              onClick={() => select((index + edits.length - 1) % edits.length)}
            />
            <button type="button" className="button secondary" onClick={() => decide(edits, false)}>
              Reject all
            </button>
            <button type="button" className="button secondary" onClick={() => decide(edits, true)}>
              Accept all
            </button>
            <IconButton
              icon="M9 5l7 7-7 7"
              label="Next edit"
              onClick={() => select((index + 1) % edits.length)}
            />
          </div>
        )}
        {/* Last, so that they stay under the thumb when the others go. */}
        <div className="choices">
          <button type="button" className="button secondary" onClick={() => decide([edit], false)}>
            Reject
          </button>
          <button type="button" className="button" onClick={() => decide([edit], true)}>
            Accept
          </button>
        </div>
      </div>
    </>
  );
}

function describe(edit: Edit, text: string) {
  const { at, removed, added } = edit;
  if (removed && added) {
    const isSame = quote(removed) === quote(added) || (isSpacing(edit) && removed.trim() !== "");
    return `Replace ${quote(removed, isSame)} with ${quote(added, isSame)}`;
  }
  if (removed) {
    return `Remove ${quote(removed)}`;
  }
  const before = text.slice(0, at).trimEnd().split(/\s/).at(-1);
  return `Add ${quote(added)} ${before ? `after ${quote(before)}` : "at the start"}`;
}

/** Puts everything into words that a screen reader would leave out. */
function quote(text: string, withSpaces = false) {
  if (text.trim() || withSpaces) {
    const words = marked(withSpaces ? text.replaceAll(" ", "[space]") : text)
      .replaceAll("\n", " [line break] ")
      .replace(/ +/g, " ");
    return `“${words.trim()}”`;
  }
  const breaks = lineBreaks(text);
  const kind = marked(text) === text ? "space" : "special space";
  return breaks > 0 ? count(breaks, "line break") : count(text.length, kind);
}

function lineBreaks(text: string) {
  return text.split("\n").length - 1;
}

function count(count: number, thing: string) {
  return count === 1 ? `a ${thing}` : `${count} ${thing}s`;
}

/** Shows line breaks too, and spaces if there would be nothing to see otherwise. */
function visible(text: string, edit: Edit) {
  const lines = marked(text).replaceAll("\n", "↵\n");
  return text.trim() && !isSpacing(edit) ? lines : lines.replaceAll(" ", "␣");
}

/** Whether an edit only changes the space between or around the same words, as in "Hi ,you". */
function isSpacing({ removed, added }: Edit) {
  return removed.replace(/\s/g, "") === added.replace(/\s/g, "");
}

/** Shows tabs, and the spaces that only look like a normal one, such as one without a line break. */
function marked(text: string) {
  return text.replaceAll("\t", "⇥").replace(/[^\S \n]/gu, "⍽");
}
