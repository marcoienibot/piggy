import { type FormEvent, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { GrowingTextarea } from "../drafts/GrowingTextarea";
import { Icon } from "../Icon";
import { showFocused } from "../keyboard";
import { useNotify } from "../Notice";
import { type AiSettings as Changes, db } from "../sync/db";
import { inOrder, saveAiSettings } from "../sync/mutations";
import { useAi } from "./AiProvider";
import {
  type Action,
  type ActionText,
  addAction,
  changeAction,
  orderActions,
  removeAction,
  resetActions,
  useActions,
} from "./actions";
import { ModelSelect, useModelName } from "./ModelSelect";
import { useSettings } from "./useSettings";
import "./ai.css";

export function AiSettings() {
  const { status } = useAi();
  const isInstalled = status?.providers.some(({ is_installed }) => is_installed);
  return (
    <>
      <section className="panel">
        <h2>AI</h2>
        <Providers />
        {isInstalled && <Choices />}
      </section>
      {isInstalled && <Buttons />}
    </>
  );
}

function Providers() {
  const { offline, status, isChecking, problem, check } = useAi();
  // The owner can have signed in or out since the last time.
  useEffect(check, [check]);

  return (
    <>
      <p>
        Piggy uses the AI programs that are signed in on your server, with your subscription and
        never with an API key. The AI gets the post or the image, and no tools to look at anything
        else on your server.
      </p>
      <ul className="ai-providers">
        {status?.providers.map(({ name, problem, models }) => (
          <li key={name}>
            <strong>{name}</strong>:{" "}
            {problem ??
              `ready, with ${models.length === 1 ? "1 model" : `${models.length} models`}`}
          </li>
        ))}
      </ul>
      {offline ? (
        <p className="muted">You are offline. This is what the server said last.</p>
      ) : (
        <>
          <p role="status" className="error">
            {!isChecking && problem}
          </p>
          <button
            type="button"
            className="button secondary"
            // Unlike a disabled one, it keeps the focus.
            aria-busy={isChecking}
            onClick={() => isChecking || check()}
          >
            {isChecking ? "Checking…" : "Check again"}
          </button>
        </>
      )}
    </>
  );
}

function Choices() {
  const { status } = useAi();
  const automatic = useModelName(status?.automatic);
  const settings = useSettings();
  const modelId = useId();
  if (!settings) {
    return null;
  }
  const save = (changes: Changes) => inOrder(() => saveAiSettings(db, changes));
  return (
    <>
      <div className="field">
        <label htmlFor={modelId}>Model</label>
        <ModelSelect
          id={modelId}
          empty={automatic ? `Automatic (${automatic})` : "Automatic"}
          value={settings.model ?? ""}
          onChange={(model) => save({ model })}
        />
      </div>
      <label className="checkbox">
        <input
          type="checkbox"
          checked={settings.describe_images ?? true}
          onChange={(event) => save({ describe_images: event.currentTarget.checked })}
        />
        Write an alt text for images that have none
      </label>
    </>
  );
}

function Buttons() {
  const { actions, isChanged } = useActions() ?? { actions: [], isChanged: false };
  /** The button as it was before the edit. */
  const [editing, setEditing] = useState<Action | "new">();
  const notify = useNotify();

  const arrow = useRef<HTMLButtonElement>(null);
  const order = actions.map(({ id }) => id).join();
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new order is what takes the focus away
  useLayoutEffect(() => {
    // Moving an element in the page takes the focus away from it.
    const button = arrow.current;
    if (!button) {
      return;
    }
    arrow.current = null;
    const other = button.nextElementSibling?.matches("[data-arrow]")
      ? button.nextElementSibling
      : button.previousElementSibling;
    (button.disabled ? (other as HTMLElement) : button).focus();
    showFocused();
  }, [order]);

  function move(button: HTMLButtonElement, index: number, by: -1 | 1) {
    const moved = actions[index];
    if (moved) {
      arrow.current = button;
      orderActions(actions.toSpliced(index, 1).toSpliced(index + by, 0, moved));
    }
  }

  function remove(action: Action, index: number) {
    focusOnEdit((actions[index + 1] ?? actions[index - 1])?.id);
    notify({ text: `“${action.label}” removed`, undo: removeAction(action) });
  }

  function close() {
    flushSync(() => setEditing(undefined));
    focusOnEdit(editing === "new" ? editing : editing?.id);
  }

  function reset() {
    focusOnEdit();
    notify({ text: "The AI buttons are reset", undo: resetActions() });
  }

  return (
    <section className="panel">
      <h2>AI buttons</h2>
      <p>They are below the text of every draft.</p>
      <ul className="editable">
        {actions.map((action, index) => (
          <li key={action.id}>
            {editing !== "new" && editing?.id === action.id ? (
              <ButtonForm
                action={editing}
                onSave={(text) => changeAction(editing, text)}
                onClose={close}
              />
            ) : (
              <>
                <strong>{action.label}</strong>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`Move ${action.label} up`}
                  data-arrow
                  disabled={index === 0}
                  onClick={(event) => move(event.currentTarget, index, -1)}
                >
                  <Icon path="M12 19V5M6 11l6-6 6 6" />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`Move ${action.label} down`}
                  data-arrow
                  disabled={index === actions.length - 1}
                  onClick={(event) => move(event.currentTarget, index, 1)}
                >
                  <Icon path="M12 5v14M6 13l6 6 6-6" />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  id={`edit-${action.id}`}
                  aria-label={`Edit ${action.label}`}
                  onClick={() => setEditing(action)}
                >
                  <Icon path="M4 20h4L19 9l-4-4L4 16zM13 7l4 4" />
                </button>
                <button
                  type="button"
                  className="icon-button"
                  aria-label={`Remove ${action.label}`}
                  onClick={() => remove(action, index)}
                >
                  <Icon path="M6 6l12 12M18 6 6 18" />
                </button>
              </>
            )}
          </li>
        ))}
      </ul>
      {editing === "new" ? (
        <ButtonForm onSave={(text) => addAction(text, actions)} onClose={close} />
      ) : (
        <div className="actions">
          <button
            type="button"
            id="edit-new"
            className="button secondary"
            onClick={() => setEditing("new")}
          >
            Add a button
          </button>
          {isChanged && (
            <button type="button" className="button secondary" onClick={reset}>
              Reset to the defaults
            </button>
          )}
        </div>
      )}
    </section>
  );
}

/** Without an id, it is the button that adds one. While its form is open, it is the first field. */
function focusOnEdit(id = "new") {
  document.getElementById(`edit-${id}`)?.focus();
}

function ButtonForm(props: {
  action?: Action;
  onSave: (text: ActionText) => Promise<unknown>;
  onClose: () => void;
}) {
  const { action, onSave, onClose } = props;
  const [label, setLabel] = useState(action?.label ?? "");
  const [prompt, setPrompt] = useState(action?.prompt ?? "");
  const [model, setModel] = useState(action?.model ?? "");
  const [error, setError] = useState("");
  const id = useId();
  const editId = `edit-${action?.id ?? "new"}`;
  const first = useRef<HTMLInputElement>(null);
  useEffect(() => first.current?.focus(), []);

  async function submit(event: FormEvent) {
    event.preventDefault();
    if (!label.trim() || !prompt.trim()) {
      setError("A button needs a name and an instruction.");
      return;
    }
    try {
      await onSave({ label: label.trim(), prompt: prompt.trim(), model });
      onClose();
    } catch (error) {
      setError(`This browser could not store it. (${error})`);
    }
  }

  return (
    <form onSubmit={submit}>
      <div className="field">
        <label htmlFor={editId}>Name</label>
        <input
          ref={first}
          id={editId}
          value={label}
          onChange={(event) => setLabel(event.currentTarget.value)}
          maxLength={100}
          autoComplete="off"
        />
      </div>
      <div className="field">
        <label htmlFor={`${id}-prompt`}>What the AI should do with the text</label>
        <GrowingTextarea
          id={`${id}-prompt`}
          value={prompt}
          onChange={setPrompt}
          maxLength={5_000}
        />
      </div>
      <div className="field">
        <label htmlFor={`${id}-model`}>Model</label>
        <ModelSelect
          id={`${id}-model`}
          empty="The same as for the rest"
          value={model}
          onChange={setModel}
        />
      </div>
      <p role="alert" className="error">
        {error}
      </p>
      <div className="actions">
        <button type="submit" className="button">
          Save
        </button>
        <button type="button" className="button secondary" onClick={onClose}>
          Cancel
        </button>
      </div>
    </form>
  );
}
