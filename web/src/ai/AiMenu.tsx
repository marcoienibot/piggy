import { type Ref, useId, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../Icon";
import { ICONS } from "../icons";
import { showFocused } from "../keyboard";
import type { Action } from "./actions";
import { ModelSelect } from "./ModelSelect";

interface Props {
  /** The button. */
  ref: Ref<HTMLButtonElement>;
  actions: Action[];
  /** There is nothing to choose now. The button stays in its place, so that the row does not change. */
  disabled: boolean;
  /** With an empty model, the action uses the one that it always does. */
  onRun: (action: Action, model: string) => void;
}

/**
 * What the AI can do with a text, behind one button. It is a dialog, so that a press outside of it only closes it. The browser
 * also closes it with Escape, and gives the focus back to the button.
 */
export function AiMenu({ ref, actions, disabled, onRun }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const modelId = useId();
  const [model, setModel] = useState("");
  const close = () => dialog.current?.close();

  useLayoutEffect(() => {
    // When another tab moves the post, the dialog stays open, but it is not a modal one any more.
    if (disabled || !dialog.current?.matches(":modal")) {
      dialog.current?.close();
    }
  });

  return (
    <>
      <button
        ref={ref}
        type="button"
        className="button secondary quiet"
        aria-haspopup="dialog"
        disabled={disabled}
        onClick={() => dialog.current?.showModal()}
      >
        <Icon path={ICONS.ai} />
        AI
      </button>
      {/* biome-ignore lint/a11y/useKeyWithClickEvents: the browser has Escape for that */}
      <dialog
        ref={dialog}
        className="menu"
        aria-label="AI"
        // What is around it belongs to it too.
        onClick={({ target, currentTarget }) => target === currentTarget && close()}
        onFocus={showFocused}
        // The model is for one run.
        onClose={() => setModel("")}
      >
        {actions.map((action) => (
          <button
            key={action.id}
            type="button"
            onClick={() => {
              close();
              onRun(action, model);
            }}
          >
            {action.label}
          </button>
        ))}
        <div className="field">
          <label htmlFor={modelId}>Model for this run</label>
          <ModelSelect id={modelId} empty="Usual model" value={model} onChange={setModel} />
        </div>
      </dialog>
    </>
  );
}
