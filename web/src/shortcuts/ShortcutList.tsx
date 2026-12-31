import { Fragment, useId, useLayoutEffect, useRef, useState } from "react";
import { Icon } from "../Icon";
import { areOn, SHORTCUTS, turnOn } from "./shortcuts";

const CTRL = navigator.platform.startsWith("Mac") ? "Cmd" : "Ctrl";

export function ShortcutList({ onClose }: { onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const titleId = useId();
  const [isOn, setIsOn] = useState(areOn);

  useLayoutEffect(() => {
    const list = dialog.current;
    list?.showModal();
    // Not the first button, so that a screen reader starts to read at the top.
    heading.current?.focus();
    // Going back in the history also takes the list away. Only a dialog that is closed gives the focus back.
    return () => list?.close();
  }, []);

  return (
    // The browser closes it with Escape, and gives the focus back.
    <dialog
      ref={dialog}
      aria-labelledby={titleId}
      // React opens it twice during development. That the first one was closed is only reported when it is open again.
      onClose={() => dialog.current?.open || onClose()}
    >
      <header className="page-header">
        <h2 ref={heading} id={titleId} tabIndex={-1}>
          Keyboard shortcuts
        </h2>
        <button
          type="button"
          className="icon-button"
          aria-label="Close"
          onClick={() => dialog.current?.close()}
        >
          <Icon path="M6 6l12 12M18 6 6 18" />
        </button>
      </header>
      <ul className="shortcuts">
        {SHORTCUTS.map(({ keys, label }) => (
          <li key={keys}>
            {label}
            <span className="muted">
              {keys.split(" ").map((key, index) => (
                <Fragment key={key}>
                  {index > 0 && " then "}
                  <kbd>{key.replace("Ctrl", CTRL)}</kbd>
                </Fragment>
              ))}
            </span>
          </li>
        ))}
      </ul>
      <label className="check">
        <input
          type="checkbox"
          checked={isOn}
          onChange={({ currentTarget }) => {
            turnOn(currentTarget.checked);
            setIsOn(areOn());
          }}
        />
        Use single keys as shortcuts
      </label>
      <p className="muted">
        Turn this off if they get in the way, for example when you speak instead of typing.{" "}
        {`${CTRL}+Enter`} still works. This browser remembers it. You find this list in the settings
        too.
      </p>
    </dialog>
  );
}
