import { useEffect, useLayoutEffect, useState } from "react";
import { flushSync } from "react-dom";
import type { Fit } from "../drafts/fit";
import { showFocused } from "../keyboard";
import { useAi } from "./AiProvider";
import { type Step, useWork } from "./AiWork";
import { type Action, useActions } from "./actions";
import { apply, corrections, follow, touchesSpecial } from "./edits";
import { maxCharacters, tooLong } from "./limit";
import { ModelSelect } from "./ModelSelect";
import { followedReview, type Result, Review } from "./Review";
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
}

/**
 * The AI buttons of a text, and what comes of them. The AI only makes suggestions, so the text can be
 * edited all the time, here and on other devices.
 */
export function AiEditor({ id, text, measure, onText }: Props) {
  const { offline, isReady, check } = useAi();
  const settings = useSettings();
  const actions = useActions()?.actions;
  const work = useWork(id);
  /** Whether the text changed while its tab was closed, by another device or in the tab "All" for example. */
  const [isOutdated, setIsOutdated] = useState(() => (work.lastText ?? text) !== text);
  const step = isOutdated ? outdated(work.step) : followed(work.step, text);
  const [model, setModel] = useState("");
  // Before the text can change again, because the edits follow one change after the other.
  useLayoutEffect(() => {
    if (isOutdated) {
      work.run()?.cancel.abort(`${CHANGED} the AI stopped.`);
      setIsOutdated(false);
    }
    if (step !== work.step) {
      work.setStep(step);
    }
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: only another text is a new version
  useEffect(() => {
    work.run()?.versions.push(text);
  }, [text]);

  /**
   * Keeps the focus here if it was here: most steps take away the button that the user pressed. The user can have opened
   * another tab and come back since a run started, so it looks for this section each time.
   */
  function go(next: Step) {
    const section = () => document.getElementById(work.key);
    const hasFocus = () => section()?.contains(document.activeElement);
    const hadFocus = hasFocus();
    flushSync(() => work.setStep(next));
    if (hadFocus && !hasFocus()) {
      section()?.focus();
    }
  }

  async function run(action: Action, model: string) {
    const { cancel, versions } = work.startRun(text);
    setModel("");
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
      go({ name: "review", from, edits, open });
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
  return (
    <section id={work.key} className="ai" aria-label="AI" tabIndex={-1} onFocus={showFocused}>
      <p role="status" className={step.name === "review" ? "visually-hidden" : "ai-status"}>
        {message(step, measure)}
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
          <button type="button" className="button secondary" onClick={() => go({ name: "ready" })}>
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
      {(step.name === "ready" || step.name === "reviewed") && isReady && !offline && (
        <div className="ai-actions">
          {actions?.map((action) => (
            <button
              key={action.id}
              type="button"
              className="button secondary"
              disabled={!canRun}
              onClick={() => run(action, model)}
            >
              {action.label}
            </button>
          ))}
          {actions && actions.length > 0 && (
            <ModelSelect
              aria-label="Model for the next AI run"
              empty="Usual model"
              value={model}
              onChange={setModel}
            />
          )}
        </div>
      )}
    </section>
  );
}

const CHANGED = "The text changed while another tab was open, so";

/**
 * What is left of a step if the text changed while its tab was closed. An edit can only follow a text if it sees every change
 * of it. Otherwise it could end up at the same words in another line.
 */
function outdated(step: Step): Step {
  if (step.name === "review") {
    return { name: "ready", message: `${CHANGED} the suggestions are gone.` };
  }
  if (step.name === "reviewed" && step.undo.length > 0) {
    return { name: "ready", message: `${CHANGED} “Undo” is gone.` };
  }
  return step;
}

/** The same step after the text changed in the open tab, here or on another device. */
function followed(step: Step, text: string): Step {
  if (step.name === "review" && step.open.from !== text) {
    return { ...step, open: followedReview(step.open, text) };
  }
  if (step.name === "reviewed" && step.from !== text) {
    return { ...step, from: text, undo: follow(step.undo, step.from, text) };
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
