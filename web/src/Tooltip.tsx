import { useEffect, useRef } from "react";

const WAIT_MS = 500;

/**
 * Shows the name of the icon button that is under the mouse, or that got the focus from the keyboard. One is enough for
 * the whole app. Screen readers know the name from the button.
 */
export function Tooltip() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const tip = ref.current as HTMLDivElement;
    /** The button that it is about, while it is there. */
    let shown: Element | undefined;
    /** The button under the mouse. */
    let over: Element | null = null;
    let timer: ReturnType<typeof setTimeout>;
    // A button that goes away does not say so.
    const removals = new MutationObserver(() => shown?.isConnected || hide());

    function show(button: Element) {
      hide();
      if (button.isConnected) {
        shown = button;
        tip.textContent = button.ariaLabel;
        tip.showPopover({ source: button as HTMLElement });
        removals.observe(document.body, { childList: true, subtree: true });
      }
    }

    function hide() {
      clearTimeout(timer);
      removals.disconnect();
      shown = undefined;
      tip.hidePopover();
    }

    function follow({ target, pointerType, clientX: x, clientY: y }: PointerEvent) {
      // It can cover the next button of a list, so the events go to what is below it.
      const button = iconButtonAt(target);
      const { left, right, top, bottom } = tip.getBoundingClientRect();
      const isOnTip = shown && x >= left && x <= right && y >= top && y <= bottom;
      if (pointerType === "touch" || button === over || (isOnTip && !button)) {
        return;
      }
      if (over) {
        hide();
      }
      over = button;
      if (button) {
        timer = setTimeout(show, WAIT_MS, button);
      }
    }

    function focus({ target }: FocusEvent) {
      const button = iconButtonAt(target);
      if (button?.matches(":focus-visible")) {
        show(button);
      }
    }

    const gone = new AbortController();
    const { signal } = gone;
    document.addEventListener("pointermove", follow, { signal });
    // The mouse leaves the window.
    document.documentElement.addEventListener("pointerleave", follow, { signal });
    document.addEventListener("focusin", focus, { signal });
    // Not with every scroll: a browser also does that to bring what has the focus into view.
    for (const type of ["focusout", "keydown", "pointerdown", "wheel"]) {
      document.addEventListener(type, hide, { capture: true, signal });
    }
    return () => {
      gone.abort();
      hide();
    };
  }, []);
  return <div ref={ref} className="tooltip" popover="manual" aria-hidden="true" />;
}

function iconButtonAt(target: EventTarget | null) {
  return target instanceof Element ? target.closest(".icon-button") : null;
}
