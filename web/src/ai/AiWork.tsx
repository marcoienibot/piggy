import {
  createContext,
  type Dispatch,
  type ReactNode,
  type SetStateAction,
  use,
  useEffect,
  useMemo,
  useState,
} from "react";
import type { Action } from "./actions";
import type { Edit } from "./edits";
import type { OpenReview, Result } from "./Review";

/** What the AI does for a text, or what came of it. */
export type Step =
  | { name: "ready"; message?: string }
  | { name: "working"; action: Action; isQueued: boolean }
  | { name: "failed"; action: Action; model: string; problem: string }
  /** The edits are all those that the AI suggested, for the text `from`. */
  | { name: "review"; from: string; edits: Edit[]; open: OpenReview }
  | ({ name: "reviewed" } & Result);

interface Run {
  tab: string | null;
  text: string;
  cancel: AbortController;
  /** The text whenever it changed since the start, so that the edits can follow it one by one. */
  versions: string[];
}

interface Work {
  tab: string | null;
  steps: Record<string, Step>;
  setSteps: Dispatch<SetStateAction<Record<string, Step>>>;
  runs: Map<string, Run>;
}

const WorkContext = createContext<Work>({
  tab: null,
  steps: {},
  setSteps: () => {},
  runs: new Map(),
});

/**
 * Keeps what the AI does for each text of a post, because the editor of a text goes away when the user opens the tab of
 * another channel.
 */
export function AiWork({ tab, children }: { tab: string | null; children: ReactNode }) {
  const [steps, setSteps] = useState<Record<string, Step>>({});
  const [runs] = useState(() => new Map<string, Run>());
  // Leaving the page cancels the runs.
  useEffect(
    () => () => {
      for (const { cancel } of runs.values()) {
        cancel.abort();
      }
    },
    [runs],
  );
  const work = useMemo(() => ({ tab, steps, setSteps, runs }), [tab, steps, runs]);
  return <WorkContext value={work}>{children}</WorkContext>;
}

const READY: Step = { name: "ready" };

/** For one text of the open tab. Two tabs can have a text with the same id. */
export function useWork(text: string) {
  const { tab, steps, setSteps, runs } = use(WorkContext);
  const key = `ai-${tab}-${text}`;
  return {
    key,
    step: steps[key] ?? READY,
    setStep: (step: Step) => setSteps((steps) => ({ ...steps, [key]: step })),
    /** The one that is going on. */
    run: () => runs.get(key),
    startRun() {
      const run: Run = { tab, text, cancel: new AbortController(), versions: [] };
      runs.set(key, run);
      return run;
    },
    endRun: () => runs.delete(key),
  };
}

/** Tells which texts the open tab has. Nobody waits any more for what the AI does for one that is gone. */
export function useTextsForAi(texts: string[]) {
  const { tab, runs } = use(WorkContext);
  useEffect(() => {
    for (const run of runs.values()) {
      if (run.tab === tab && !texts.includes(run.text)) {
        run.cancel.abort();
      }
    }
  });
}
