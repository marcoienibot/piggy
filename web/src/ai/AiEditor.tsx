import { useEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { Fit } from "../drafts/fit";
import { showFocused } from "../keyboard";
import { useAi } from "./AiProvider";
import { type Action, useActions } from "./actions";
import { apply, corrections, type Edit, follow, touchesSpecial } from "./edits";
import { maxCharacters, tooLong } from "./limit";
import { ModelSelect } from "./ModelSelect";
import { type Result, Review } from "./Review";
import { edit } from "./server";
import { useSettings } from "./useSettings";
import "./ai.css";

interface Props {
  text: string;
  /** How long the text may be, and how long another one in its place would be. */
  measure?: (text: string) => Fit | undefined;
  onText: (text: string) => void;
}

type Step =
  | { name: "ready"; message?: string }
  | { name: "working"; action: Action; isQueued: boolean }
  | { name: "failed"; action: Action; model: string; problem: string }
  /** The edits are for the text `from`. */
  | { name: "review"; from: string; edits: Edit[] }
  | ({ name: "reviewed" } & Result);

/**
 * The AI buttons of a text, and what comes of them. The AI only makes suggestions, so the text can be
 * edited all the time, here and on other devices.
 */
export function AiEditor({ text, measure, onText }: Props) {
  const { offline, isReady, check } = useAi();
  const settings = useSettings();
  const actions = useActions()?.actions;
  const [step, setStep] = useState<Step>({ name: "ready" });
  const [model, setModel] = useState("");
  const section = useRef<HTMLElement>(null);
  const cancel = useRef(new AbortController());
  /** During a run, every text since its start, so that the edits can follow them one by one. */
  const versions = useRef<string[]>(undefined);
  useEffect(() => {
    versions.current?.push(text);
  }, [text]);
  if (step.name === "reviewed" && step.from !== text) {
    setStep({ ...step, from: text, undo: follow(step.undo, step.from, text) });
  }
  // Leaving the page cancels the run.
  useEffect(() => () => cancel.current.abort(), []);

  /** Keeps the focus here if it was here: most steps take away the button that the user pressed. */
  function go(next: Step) {
    const hadFocus = section.current?.contains(document.activeElement);
    flushSync(() => setStep(next));
    if (hadFocus && !section.current?.contains(document.activeElement)) {
      section.current?.focus();
    }
  }

  async function run(action: Action, model: string) {
    cancel.current = new AbortController();
    const { signal } = cancel.current;
    const texts: string[] = [];
    versions.current = texts;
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
        signal,
      );
      let edits = corrections(text, answer);
      if (edits.length === 0) {
        go({ name: "ready", message: `${action.label}: the AI found nothing to change.` });
        return;
      }
      let from = text;
      for (const version of texts) {
        edits = follow(edits, from, version);
        from = version;
      }
      go({ name: "review", from, edits });
    } catch (error) {
      if (signal.aborted) {
        go({ name: "ready", message: "Canceled." });
        return;
      }
      const problem = error instanceof Error ? error.message : String(error);
      go({ name: "failed", action, model, problem });
      // The owner may have signed out of a provider.
      check();
    } finally {
      versions.current = undefined;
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
    <section ref={section} className="ai" aria-label="AI" tabIndex={-1} onFocus={showFocused}>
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
        <button type="button" className="button secondary" onClick={() => cancel.current.abort()}>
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
          from={step.from}
          edits={step.edits}
          measure={measure}
          onText={onText}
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
