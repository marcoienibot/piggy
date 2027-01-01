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
import { type Edit, follow } from "./edits";
import { followedReview, type OpenReview, type Result } from "./Review";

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
  /** The text at the start, and after every change that the user typed since then, so that the edits can follow it. */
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

/** Two tabs can have a text with the same id. */
function keyOf(tab: string | null, text: string) {
  return `ai-${tab}-${text}`;
}

/** For one text of the open tab. */
export function useWork(text: string) {
  const { tab, setSteps, runs } = use(WorkContext);
  const key = keyOf(tab, text);
  const step = use(StepsContext)[key] ?? READY;
  return {
    key,
    step,
    /** What the text has to say, if there are edits for it, or if there will be. */
    from: textOf(step, runs.get(key)),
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

function textOf(step: Step, run?: Run) {
  switch (step.name) {
    case "working":
      return run?.versions.at(-1);
    case "review":
      return step.open.from;
    case "reviewed":
      return step.from;
  }
}

/**
 * For what the user types into a text of the open tab. The edits move with that and with no other change, because one can
 * only follow a text if it sees every change of it. A text from the database can have several of them at once, and then an edit
 * could end up at the same words in another line.
 */
export function useFollow() {
  const { tab, setSteps, runs } = use(WorkContext);
  return (text: string, typed: string) => {
    const key = keyOf(tab, text);
    runs.get(key)?.versions.push(typed);
    setSteps((steps) => {
      const step = steps[key];
      return step ? { ...steps, [key]: followed(step, typed) } : steps;
    });
  };
}

function followed(step: Step, typed: string): Step {
  switch (step.name) {
    case "review":
      return { ...step, open: followedReview(step.open, typed) };
    case "reviewed":
      return { ...step, from: typed, undo: follow(step.undo, step.from, typed) };
    default:
      return step;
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
