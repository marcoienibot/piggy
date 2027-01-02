import { useLiveQuery } from "dexie-react-hooks";
import { type ActionChanges, type Db, db, type Row, rowsOf, view } from "../sync/db";
import { newId } from "../sync/ids";
import { inOrder, resetAiAction, saveAiAction } from "../sync/mutations";

/** An AI button of the composer. */
export interface Action extends Required<Omit<ActionChanges, "removed">> {
  id: string;
}

/** Only what the user changed about them is stored, so they can still get better. */
const DEFAULTS: Action[] = [
  {
    id: "00000000-0000-7000-8000-000000000001",
    label: "Fix grammar",
    prompt:
      "Fix the grammar, the spelling and the punctuation. Change nothing else: keep the author's words and style.",
    model: "",
    position: 1,
  },
  {
    id: "00000000-0000-7000-8000-000000000002",
    label: "Simplify",
    prompt:
      "Make it easier to read, with simple words and short sentences. Keep the meaning and the tone.",
    model: "",
    position: 2,
  },
  {
    id: "00000000-0000-7000-8000-000000000003",
    label: "Shorten to fit",
    prompt:
      "Shorten it until it has no more than the most characters allowed. If there is no such limit, make it about a third shorter. Keep what matters most, and the author's words where possible.",
    model: "",
    position: 3,
  },
  {
    id: "00000000-0000-7000-8000-000000000004",
    label: "Make it punchier",
    prompt:
      "Make it more direct and lively, with a first line that makes people want to read on. Do not add facts, hashtags or emoji.",
    model: "",
    position: 4,
  },
];

/** What a button is called and does. */
export type ActionText = Pick<Action, "label" | "prompt" | "model">;

async function changedActions(db: Db) {
  const rows = (await rowsOf(db, "ai_action").toArray()) as Row<"ai_action">[];
  // A button that was reset is empty until the server has forgotten it.
  return rows
    .map((row) => ({ id: row.id, changes: view(row) ?? {} }))
    .filter(({ changes }) => Object.keys(changes).length > 0);
}

/** The buttons in their order, and whether they are not the default ones. `undefined` while loading. */
export function useActions(): { actions: Action[]; isChanged: boolean } | undefined {
  return useLiveQuery(async () => {
    const changed = await changedActions(db);
    const byId = new Map(changed.map(({ id, changes }) => [id, changes]));
    const defaults = DEFAULTS.map((action) => ({ ...action, ...byId.get(action.id) }));
    const own = changed
      .map(({ id, changes }) => ({ id, label: "", prompt: "", model: "", position: 0, ...changes }))
      // One that was removed can come back without the rest if it was changed offline.
      .filter(({ id, label, prompt }) => label && prompt && !DEFAULTS.some((it) => it.id === id));
    const actions = [...defaults, ...own]
      .filter(({ removed }: ActionChanges) => !removed)
      .sort((a, b) => a.position - b.position || a.id.localeCompare(b.id));
    return { actions, isChanged: changed.length > 0 };
  });
}

export function addAction(text: ActionText, actions: Action[]) {
  const position = (actions.at(-1)?.position ?? 0) + 1;
  return inOrder(() => saveAiAction(db, newId(), { ...text, position }));
}

/** Stores only what the user changed, so that the rest can still change on another device. */
export async function changeAction({ id, ...before }: Action, text: ActionText) {
  const changes = Object.entries(text).filter(
    ([key, value]) => value !== before[key as keyof ActionText],
  );
  if (changes.length > 0) {
    await inOrder(() => saveAiAction(db, id, Object.fromEntries(changes)));
  }
}

/** Stores the buttons in this order. */
export function orderActions(actions: Action[]) {
  return inOrder(() =>
    db.transaction("rw", db.rows, db.outbox, async () => {
      for (const [index, { id, position }] of actions.entries()) {
        if (position !== index + 1) {
          await saveAiAction(db, id, { position: index + 1 });
        }
      }
    }),
  );
}

/** Returns a function that brings the button back. */
export function removeAction({ id, ...action }: Action): () => Promise<unknown> {
  if (DEFAULTS.some((action) => action.id === id)) {
    inOrder(() => saveAiAction(db, id, { removed: true }));
    return () => inOrder(() => saveAiAction(db, id, { removed: false }));
  }
  inOrder(() => resetAiAction(db, id));
  return () => inOrder(() => saveAiAction(db, id, action));
}

/** Makes the buttons what they were at first. Returns a function that takes that back. */
export function resetActions(): () => Promise<unknown> {
  const before = inOrder(() =>
    db.transaction("rw", db.rows, db.outbox, async () => {
      const changed = await changedActions(db);
      await Promise.all(changed.map(({ id }) => resetAiAction(db, id)));
      return changed;
    }),
  );
  return () =>
    inOrder(async () => {
      const changed = await before;
      await Promise.all(changed.map(({ id, changes }) => saveAiAction(db, id, changes)));
    });
}
