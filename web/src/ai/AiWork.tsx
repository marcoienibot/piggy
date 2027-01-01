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
  /** A reason that is a text is for the user. */
  cancel: AbortController;
  /** The text at the start, and whenever it changed in the open tab since then, so that the edits can follow it. */
  versions: string[];
}

interface Work {
  tab: string | null;
  setSteps: Dispatch<SetStateAction<Record<string, Step>>>;
  runs: Map<string, Run>;
}

const WorkContext = createContext<Work>({ tab: null, setSteps: () => {}, runs: new Map() });
/** Apart from the rest, because a step can change with every key, and most of the page does not show it. */
const StepsContext = createContext<Record<string, Step>>({});

/**
 * Keeps what the AI does for each text of a post, because the editor of a text goes away when the user opens the tab of
 * another channel.
 */
export function AiWork(props: {
  tab: string | null;
  /** Whether a tab that is closed is still there, and has this text. */
  hasText: (tab: string | null, text: string) => boolean;
  children: ReactNode;
}) {
  const { tab, hasText, children } = props;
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
  // Nobody could cancel such a run any more, and the next one would wait for it.
  useEffect(() => {
    for (const run of runs.values()) {
      if (run.tab !== tab && !hasText(run.tab, run.text)) {
        run.cancel.abort();
      }
    }
  });
  const work = useMemo(() => ({ tab, setSteps, runs }), [tab, runs]);
  return (
    <WorkContext value={work}>
      <StepsContext value={steps}>{children}</StepsContext>
    </WorkContext>
  );
}

const READY: Step = { name: "ready" };

/** For one text of the open tab. Two tabs can have a text with the same id. */
export function useWork(text: string) {
  const { tab, setSteps, runs } = use(WorkContext);
  const key = `ai-${tab}-${text}`;
  const step = use(StepsContext)[key] ?? READY;
  return {
    key,
    step,
    /** What the text was when its tab was open last, if the AI did something for that one. */
    lastText: lastText(step, runs.get(key)),
    setStep: (step: Step) => setSteps((steps) => ({ ...steps, [key]: step })),
    /** The one that is going on. */
    run: () => runs.get(key),
    startRun(from: string) {
      const run: Run = { tab, text, cancel: new AbortController(), versions: [from] };
      runs.set(key, run);
      return run;
    },
    endRun: () => runs.delete(key),
  };
}

function lastText(step: Step, run?: Run) {
  switch (step.name) {
    case "working":
      return run?.versions.at(-1);
    case "review":
      return step.open.from;
    case "reviewed":
      return step.from;
  }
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
