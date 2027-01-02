import { useLiveQuery } from "dexie-react-hooks";
import {
  createContext,
  type ReactNode,
  use,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from "react";
import { type AiSettings, db } from "../sync/db";
import { type Action, useActions } from "./actions";
import { getStatus, type Status } from "./server";
import { useSettings } from "./useSettings";

interface Ai {
  offline: boolean;
  /** What the server said last, maybe before Piggy was opened. */
  status: Status | undefined;
  /** Whether there is a model that can be used. */
  isReady: boolean;
  /** What it can do with a text. `undefined` while loading. */
  actions: Action[] | undefined;
  settings: AiSettings | undefined;
  isChecking: boolean;
  /** Why the last check gave no answer, or empty. */
  problem: string;
  /** Asks the server again. */
  check: () => void;
  /** Asks the server, unless that happened already. */
  start: () => void;
}

const AiContext = createContext<Ai>({
  offline: false,
  status: undefined,
  isReady: false,
  actions: undefined,
  settings: undefined,
  isChecking: false,
  problem: "",
  check: () => {},
  start: () => {},
});

const STATUS = "ai";

export function AiProvider({ offline, children }: { offline: boolean; children: ReactNode }) {
  const status = useLiveQuery(async () => (await db.meta.get(STATUS))?.value as Status | undefined);
  // Here and not in the editor of a text. Each tab of a post has a new one, and its AI button would be missing for a moment.
  const actions = useActions()?.actions;
  const settings = useSettings();
  // The server starts programs to find out, so it is only asked once something needs to know.
  const [checks, setChecks] = useState(0);
  const check = useCallback(() => setChecks((checks) => checks + 1), []);
  const start = useCallback(() => setChecks((checks) => checks || 1), []);
  const [isChecking, setIsChecking] = useState(false);
  const [problem, setProblem] = useState("");

  useEffect(() => {
    if (checks === 0 || offline) {
      return;
    }
    const gone = new AbortController();
    setIsChecking(true);
    const ask = async () => {
      try {
        const value = await getStatus(gone.signal);
        gone.signal.throwIfAborted();
        // Stored, so that the buttons are there at once the next time, and Piggy knows offline too.
        await db.meta.put({ key: STATUS, value });
        setProblem("");
      } catch (error) {
        if (!gone.signal.aborted) {
          // What the server said last is still the best guess.
          setProblem(error instanceof Error ? error.message : String(error));
        }
      }
      if (!gone.signal.aborted) {
        setIsChecking(false);
      }
    };
    ask();
    return () => {
      gone.abort();
      setIsChecking(false);
    };
  }, [checks, offline]);

  const ai = useMemo(() => {
    const isReady = status?.providers.some(({ models }) => models.length > 0) ?? false;
    return { offline, status, isReady, actions, settings, isChecking, problem, check, start };
  }, [offline, status, actions, settings, isChecking, problem, check, start]);
  return <AiContext value={ai}>{children}</AiContext>;
}

export function useAi(): Ai {
  const ai = use(AiContext);
  const { start } = ai;
  useEffect(start, [start]);
  return ai;
}
