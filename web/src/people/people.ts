import { useLiveQuery } from "dexie-react-hooks";
import { useMemo } from "react";
import { listed } from "../channels/useChannels";
import { type Rules, useRules, type Written } from "../rules/useRules";
import { type Db, db, loadNamed, type Person } from "../sync/db";

export interface KnownPerson extends Person {
  id: string;
}

/** Everybody in the address book, by name. `undefined` while loading. */
export function usePeople(): KnownPerson[] | undefined {
  return useLiveQuery(() => loadPeople());
}

export function loadPeople(from: Db = db): Promise<KnownPerson[]> {
  return loadNamed(from, "person");
}

/** The rules, and what the address book has now. */
export interface PostRules extends Rules {
  /** What a platform gets instead of a text of the user. */
  writeOut: (text: string, platform: string) => Written;
}

/** Empty while the rules or the address book are loading: what goes out depends on both. */
export function usePostRules(): { rules?: PostRules; error?: string } {
  const { rules, error } = useRules();
  const people = usePeople();
  return useMemo(
    () => ({ rules: rules && people && withPeople(rules, people), error }),
    [rules, people, error],
  );
}

export function withPeople(rules: Rules, people: Person[]): PostRules {
  // The rules get the whole address book each time, which takes too long for every post of a thread.
  const writeOut = (text: string, platform: string) =>
    text.includes("@{") ? rules.writeOut(text, platform, people) : { text, people: [] };
  return { ...rules, writeOut };
}

/** Such as "“Alice Rossi” on LinkedIn, @alice on Threads and X". */
export function describeTexts(texts: { text: string; network: string }[]): string {
  const networks = new Map<string, Set<string>>();
  for (const { text, network } of texts.toSorted((a, b) => a.network.localeCompare(b.network))) {
    networks.set(text, (networks.get(text) ?? new Set()).add(network));
  }
  const parts = [...networks].map(([text, names]) => {
    // Everything else are only words. On Discord, a handle starts with "<".
    const shown = /^<?@/.test(text) ? text : `“${text}”`;
    return `${shown} on ${listed([...names])}`;
  });
  return parts.join(", ");
}
