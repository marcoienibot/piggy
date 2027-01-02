import {
  createContext,
  type ReactNode,
  use,
  useCallback,
  useEffect,
  useEffectEvent,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { showFocused } from "./keyboard";
import { db } from "./sync/db";
import { newId } from "./sync/ids";
import { keepFilesOnServer } from "./sync/outbox";

/** How long an undo is offered. */
export const UNDO_MS = 10_000;

interface Notice {
  text: string;
  undo?: () => Promise<unknown>;
  /** The draft that it is about. Its changes can only be undone one after the other, the newest one first. */
  draft?: string;
  /** An undo puts the focus back there: on what had it when it happened, or on the heading for `null`. */
  place?: Element | null;
}

interface Shown extends Notice {
  id: string;
  /** The undo has started. */
  isBusy?: boolean;
}

/** Returns a function that puts another notice in the same place. */
type Notify = (notice: Notice) => (instead: Notice) => void;

const NoticeContext = createContext<Notify>(() => () => {});

/** Returns a function that shows a message at the bottom of the page, with a way to undo what happened. */
export function useNotify() {
  return use(NoticeContext);
}

const OldContext = createContext<(draft: string) => () => void>(() => () => {});

/**
 * Returns a function for when a draft is about to go out. What it returns takes away the notices that the draft had
 * by then, because an undo would come too late.
 */
export function useOldNotices() {
  return use(OldContext);
}

export function NoticeProvider({ children }: { children: ReactNode }) {
  const [notices, setNotices] = useState<Shown[]>([]);

  const show = useCallback((notice: Shown) => {
    setNotices((notices) => {
      const index = notices.findIndex(({ id }) => id === notice.id);
      return index < 0 ? [...notices, notice] : notices.with(index, notice);
    });
  }, []);

  const notify = useCallback(
    (notice: Notice) => {
      const { place = document.activeElement } = notice;
      const shown = { id: newId(), place };
      show({ ...notice, ...shown });
      return (instead: Notice) => show({ ...instead, ...shown });
    },
    [show],
  );

  function oldOf(draft: string) {
    const old = notices.filter((notice) => notice.draft === draft);
    // One that says in the meantime that something did not work is another one, and stays.
    return () => setNotices((notices) => notices.filter((notice) => !old.includes(notice)));
  }

  function close({ id }: Shown) {
    setNotices((notices) => notices.filter((notice) => notice.id !== id));
  }

  async function undo(notice: Shown) {
    const { place } = notice;
    const isThere = place?.isConnected && place !== document.body;
    const focused = document.activeElement;
    // The button goes away. With Ctrl+Z, the focus is somewhere else, and can stay there.
    const isLost = place === null || focused === document.body || focused?.closest(".notice");
    if (isThere || isLost) {
      // The page only scrolls to what had the focus, because the heading can be far above.
      const target = isThere ? (place as HTMLElement) : document.querySelector("h1");
      target?.focus({ preventScroll: !isThere });
    }
    // Until it is undone, nobody can undo what is older.
    show({ ...notice, isBusy: true });
    try {
      await notice.undo?.();
      close(notice);
    } catch (error) {
      show({ ...notice, text: `That did not work. ${error}` });
    }
  }

  return (
    <NoticeContext value={notify}>
      <OldContext value={oldOf}>{children}</OldContext>
      {/* Not atomic: only the new one is read out. */}
      <div role="status" aria-atomic={false}>
        {notices.length > 0 && <Notices notices={notices} onClose={close} onUndo={undo} />}
      </div>
    </NoticeContext>
  );
}

interface Props {
  notices: Shown[];
  onClose: (notice: Shown) => void;
  onUndo: (notice: Shown) => void;
}

/** The newest one is the last, so that the others keep their place when an old one goes away. */
function Notices({ notices, onClose, onUndo }: Props) {
  const [hasFocus, setHasFocus] = useState(false);
  const [hasPointer, setHasPointer] = useState(false);
  const isHeld = hasFocus || hasPointer;

  const list = useRef<HTMLUListElement>(null);
  // For the style sheet, which keeps what has the focus out from under them.
  useLayoutEffect(() => {
    const { style } = document.documentElement;
    let height = 0;
    const observer = new ResizeObserver(() => {
      const before = height;
      height = list.current?.offsetHeight ?? 0;
      style.setProperty("--notices", `${height}px`);
      // Only then can they cover something else.
      if (height > before) {
        showFocused();
      }
    });
    observer.observe(list.current as Element);
    return () => {
      observer.disconnect();
      style.removeProperty("--notices");
    };
  }, []);

  const newest = notices.at(-1)?.id;
  const showNewest = useEffectEvent(() => {
    // The user can be busy with an older one.
    if (list.current && !isHeld) {
      list.current.scrollTop = list.current.scrollHeight;
    }
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: only a new one can be out of view
  useEffect(() => showNewest(), [newest]);

  // biome-ignore lint/correctness/useExhaustiveDependencies: a button that goes away does not say that it loses the focus
  useEffect(() => {
    setHasFocus(Boolean(list.current?.contains(document.activeElement)));
  }, [notices]);

  useEffect(() => {
    // If a notice goes away under the pointer, the browser does not always say that the pointer leaves the list.
    const follow = ({ target }: Event) =>
      setHasPointer(Boolean(list.current?.contains(target as Node)));
    document.addEventListener("pointerover", follow);
    return () => document.removeEventListener("pointerover", follow);
  }, []);

  useEffect(() => {
    if (isHeld) {
      const keep = () => keepFiles(2 * UNDO_MS);
      keep();
      const timer = setInterval(keep, UNDO_MS);
      return () => clearInterval(timer);
    }
  }, [isHeld]);

  return (
    <ul
      ref={list}
      className="floating notices"
      onFocus={() => setHasFocus(true)}
      onBlur={() => setHasFocus(false)}
      onPointerLeave={() => setHasPointer(false)}
    >
      {notices.map((notice) => (
        <Item
          key={notice.id}
          notice={notice}
          isHeld={isHeld}
          canUndo={
            Boolean(notice.undo) &&
            (!notice.draft || notices.findLast(({ draft }) => draft === notice.draft) === notice)
          }
          onClose={() => onClose(notice)}
          onUndo={() => onUndo(notice)}
        />
      ))}
    </ul>
  );
}

function Item(props: {
  notice: Shown;
  /** The user is about to press a button, so nothing goes away. */
  isHeld: boolean;
  canUndo: boolean;
  onClose: () => void;
  onUndo: () => void;
}) {
  const { notice, isHeld, canUndo, onUndo } = props;
  const { isBusy } = notice;
  const onClose = useEffectEvent(props.onClose);
  // The time starts again when the button comes back.
  useEffect(() => {
    if (!isHeld && !isBusy) {
      if (canUndo) {
        keepFiles(UNDO_MS);
      }
      const timer = setTimeout(onClose, UNDO_MS);
      return () => clearTimeout(timer);
    }
  }, [isHeld, isBusy, canUndo]);

  return (
    <li className="notice">
      <span id={notice.id}>{notice.text}</span>
      {canUndo && (
        <button
          type="button"
          className="button"
          aria-describedby={notice.id}
          disabled={isBusy}
          onClick={onUndo}
        >
          Undo
        </button>
      )}
    </li>
  );
}

/** An undo can need files that only the server has. */
function keepFiles(ms: number) {
  keepFilesOnServer(db, ms).catch(console.error);
}
