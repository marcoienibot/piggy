import { createContext, type ReactNode, use, useEffect, useState } from "react";

/** How long an undo is offered. */
export const UNDO_MS = 10_000;

interface Notice {
  text: string;
  undo?: () => Promise<unknown>;
}

const NoticeContext = createContext<(notice: Notice) => void>(() => {});

/** Returns a function that shows a message at the bottom of the page, with a way to undo what happened. */
export function useNotify() {
  return use(NoticeContext);
}

export function NoticeProvider({ children }: { children: ReactNode }) {
  const [notice, setNotice] = useState<Notice | null>(null);

  useEffect(() => {
    if (notice) {
      const timer = setTimeout(() => setNotice(null), UNDO_MS);
      return () => clearTimeout(timer);
    }
  }, [notice]);

  async function undo() {
    setNotice(null);
    try {
      await notice?.undo?.();
    } catch (error) {
      setNotice({ text: `That did not work. ${error}` });
    }
  }

  return (
    <NoticeContext value={setNotice}>
      {children}
      <div role="status">
        {notice && (
          <div className="floating notice">
            {notice.text}
            {notice.undo && (
              <button type="button" className="button" onClick={undo}>
                Undo
              </button>
            )}
          </div>
        )}
      </div>
    </NoticeContext>
  );
}
