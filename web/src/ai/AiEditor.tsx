import { type ReactNode, useLayoutEffect, useRef } from "react";
import { flushSync } from "react-dom";
import type { Fit } from "../drafts/fit";
import { showFocused } from "../keyboard";
import { AiMenu } from "./AiMenu";
import { useAi } from "./AiProvider";
import { type Step, useWork } from "./AiWork";
import { type Action, useActions } from "./actions";
import { apply, corrections, follow, touchesSpecial } from "./edits";
import { maxCharacters, tooLong } from "./limit";
import { type Result, Review, showEdit } from "./Review";
import { edit } from "./server";
import { useSettings } from "./useSettings";
import "./ai.css";

interface Props {
  /** Of the text. */
  id: string;
  text: string;
  /** How long the text may be, and how long another one in its place would be. */
  measure?: (text: string) => Fit | undefined;
  onText: (text: string) => void;
  /** What comes before the AI in the row of tools. */
  children: ReactNode;
}

/**
 * The tools of a text with those of the AI at the end, and what comes of them. The AI only makes suggestions, so the text can
 * be edited all the time, here and on other devices.
 */
export function AiEditor({ id, text, measure, onText, children }: Props) {
  const { offline, isReady, check } = useAi();
  const settings = useSettings();
  const actions = useActions()?.actions;
  const work = useWork(id);
  const menu = useRef<HTMLButtonElement>(null);
  const isOther = work.from !== undefined && work.from !== text;
  const step = isOther ? dropped(work.step) : work.step;
  // Now, because the buttons go away with their step.
  const hadFocus = isOther && hasFocus();
  useLayoutEffect(() => {
    if (!isOther) {
      return;
    }
    work.run()?.cancel.abort(`${OTHER} the AI stopped.`);
    if (step !== work.step) {
      work.setStep(step);
      keepFocus(hadFocus);
    }
  });

  /** The user can have opened another tab and come back since a run started, so this looks for the section each time. */
  function section() {
    return document.getElementById(work.key);
  }

  function hasFocus() {
    return section()?.contains(document.activeElement) ?? false;
  }

  /** Whether the user waits here, and does not write or read something else. */
  function isWatched() {
    const box = section()?.getBoundingClientRect();
    if (!box || !hasFocus()) {
      return false;
    }
    // What is under the status line or the tab bar cannot be seen.
    const { scrollPaddingTop, scrollPaddingBottom } = getComputedStyle(document.documentElement);
    const top = Number.parseFloat(scrollPaddingTop) || 0;
    const bottom = innerHeight - (Number.parseFloat(scrollPaddingBottom) || 0);
    return box.bottom >= top && box.top <= bottom;
  }

  /** Most steps take away the button that the user pressed. */
  function keepFocus(hadFocus: boolean) {
    if (hadFocus && !hasFocus()) {
      section()?.focus();
    }
  }

  function go(next: Step) {
    const hadFocus = hasFocus();
    flushSync(() => work.setStep(next));
    keepFocus(hadFocus);
  }

  async function run(action: Action, model: string) {
    const { cancel, versions } = work.startRun(text);
    go({ name: "working", action, isQueued: false });
    const fit = measure?.(text);
    const request = {
      instruction: action.prompt,
      post: text,
      max_characters: fit && maxCharacters(text, fit),
      model: model || action.model || settings?.model || "",
    };
    try {
      const answer = await edit(
        request,
        (state) => go({ name: "working", action, isQueued: state === "queued" }),
        cancel.signal,
      );
      let edits = corrections(text, answer);
      if (edits.length === 0) {
        go({ name: "ready", message: `${action.label}: the AI found nothing to change.` });
        return;
      }
      let from = text;
      for (const version of versions) {
        edits = follow(edits, from, version);
        from = version;
      }
      const open = { from, edits, undo: [], accepted: 0, position: 0 };
      const wasWatched = isWatched();
      go({ name: "review", from, edits, open });
      if (wasWatched) {
        // The review is much higher than what was there, so the edit and the buttons can be off the screen.
        showEdit(section());
      }
    } catch (error) {
      const { aborted, reason } = cancel.signal;
      if (aborted) {
        go({ name: "ready", message: typeof reason === "string" ? reason : "Canceled." });
        return;
      }
      const problem = error instanceof Error ? error.message : String(error);
      go({ name: "failed", action, model, problem });
      // The owner may have signed out of a provider.
      check();
    } finally {
      work.endRun();
    }
  }

  function undo({ accepted, undo }: Result) {
    onText(apply(text, undo));
    const message =
      undo.length === accepted
        ? "The old text is back."
        : "The old text is back, except where you changed it since.";
    go({ name: "ready", message });
  }

  const canRun = isReady && settings && !offline && text.trim() !== "";
  const news = message(step, measure);
  return (
    <div className="ai-tools">
      <div className="tools">
        {children}
        {isReady && !offline && actions && actions.length > 0 && (
          <AiMenu
            ref={menu}
            actions={actions}
            disabled={!canRun || step.name === "working" || step.name === "review"}
            onRun={(action, model) => {
              run(action, model);
              section()?.focus();
            }}
          />
        )}
      </div>
      <section
        id={work.key}
        className="ai"
        // Otherwise a screen reader would list one for each post.
        aria-label={news && "AI"}
        tabIndex={-1}
        onFocus={showFocused}
      >
        <p role="status" className={step.name === "review" ? "visually-hidden" : "ai-status"}>
          {news}
        </p>
        {step.name === "failed" && (
          <div className="actions">
            <button
              type="button"
              className="button secondary"
              disabled={!canRun}
              onClick={() => run(step.action, step.model)}
            >
              Try again
            </button>
            <button
              type="button"
              className="button secondary"
              onClick={() => {
                go({ name: "ready" });
                // This section has nothing to say any more.
                menu.current?.focus();
              }}
            >
              Dismiss
            </button>
          </div>
        )}
        {step.name === "working" && (
          <button
            type="button"
            className="button secondary"
            onClick={() => work.run()?.cancel.abort()}
          >
            Cancel
          </button>
        )}
        {step.name === "reviewed" && step.undo.length > 0 && (
          <button type="button" className="button secondary" onClick={() => undo(step)}>
            Undo
          </button>
        )}
        {step.name === "review" && (
          <Review
            text={text}
            open={step.open}
            measure={measure}
            onText={onText}
            onChange={(open) => work.setStep({ ...step, open })}
            onEnd={(result) => go({ name: "reviewed", ...result })}
          />
        )}
      </section>
    </div>
  );
}

const OTHER = "The text is another one now, so";

/** What is left of a step if its text became another one in any other way than by typing, such as on another device. */
function dropped(step: Step): Step {
  if (step.name === "review") {
    return { name: "ready", message: `${OTHER} the suggestions are gone.` };
  }
  if (step.name === "reviewed" && step.undo.length > 0) {
    return { name: "ready", message: `${OTHER} “Undo” is gone.` };
  }
  return step;
}

function message(step: Step, measure: Props["measure"]) {
  switch (step.name) {
    case "ready":
      return step.message;
    case "working":
      return step.isQueued
        ? `${step.action.label}: waiting for its turn…`
        : `${step.action.label}: the AI is working…`;
    case "failed":
      return step.problem;
    case "review":
      // It stays while the user decides about them, so it is about the past.
      return [
        `The AI suggested ${edits(step.edits.length)}.`,
        step.edits.some(touchesSpecial) && "It suggested changing a link, a mention or a hashtag.",
        tooLong(measure?.(apply(step.from, step.edits))),
      ]
        .filter(Boolean)
        .join(" ");
    case "reviewed":
      return step.accepted > 0 ? `${edits(step.accepted)} accepted.` : "Nothing was changed.";
  }
}

function edits(count: number) {
  return count === 1 ? "1 edit" : `${count} edits`;
}
