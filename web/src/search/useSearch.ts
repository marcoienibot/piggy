import { useLiveQuery } from "dexie-react-hooks";
import { useDeferredValue, useMemo, useState } from "react";
import { useLocation } from "react-router";
import { useChannels } from "../channels/useChannels";
import { LISTS, type List, type Lists, listsOf } from "../publish/lists";
import { usePosts } from "../publish/usePublishing";
import { db, type Row, rowsOf, view } from "../sync/db";
import { useIsComplete } from "../sync/useSync";
import { textOf, wordsOf } from "./search";

/** The search on the page with one of the lists. `all` and `shown` are undefined while loading. */
export function useSearch(list: List) {
  const posts = usePosts();
  const channels = useChannels();
  const [text, setText] = useSearchText();
  // The field stays quick while a long list catches up.
  const words = wordsOf(useDeferredValue(text)).join(" ");
  const isSearching = words !== "";
  // Only then, because there can be many. When the user begins to type, the list stays as it is until they are here.
  const altTexts = useLiveQuery(async () => (isSearching ? loadAltTexts() : null), [isSearching]);

  const lists = useMemo(() => posts && listsOf(posts), [posts]);
  const texts = useMemo(() => {
    if (!lists || !channels || !altTexts) {
      return undefined;
    }
    const entries = LISTS.flatMap((list) => lists[list]);
    return new Map(entries.map((entry) => [entry, textOf(entry, channels, altTexts)]));
  }, [lists, channels, altTexts]);
  const found = useMemo(() => {
    if (!lists || !texts || !words) {
      return undefined;
    }
    const parts = words.split(" ");
    const isFound = (text = "") => parts.every((part) => text.includes(part));
    const found = LISTS.map((list) => [list, lists[list].filter((one) => isFound(texts.get(one)))]);
    return Object.fromEntries(found) as Lists;
  }, [lists, texts, words]);

  const isComplete = useIsComplete();
  const isEmpty = lists?.[list].length === 0;
  const isReady = channels !== undefined && altTexts !== undefined && (isComplete || !isEmpty);
  return {
    list,
    channels,
    text,
    setText,
    all: isReady ? lists?.[list] : undefined,
    shown: isReady ? (found ?? lists)?.[list] : undefined,
    found,
    /** The list is empty, but only because this browser does not have everything yet. */
    isMissing: isComplete === false && isEmpty,
  };
}

/** It is in the address, so that it is still there when the user comes back from a post. */
function useSearchText() {
  const { search } = useLocation();
  const [text, setText] = useState(new URLSearchParams(search).get("q") ?? "");
  function change(text: string) {
    setText(text);
    try {
      // Not with the router, which would make another page of it, with another place to come back to.
      history.replaceState(history.state, "", text ? `?${queryOf(text)}` : location.pathname);
    } catch {
      // Safari allows 100 of these in 30 seconds. The next one works again.
    }
  }
  return [text, change] as const;
}

/** For the address of a page with a list. */
export function queryOf(text: string) {
  return new URLSearchParams({ q: text }).toString();
}

async function loadAltTexts() {
  const rows = (await rowsOf(db, "media").toArray()) as Row<"media">[];
  return new Map(rows.map((row) => [row.id, view(row)?.alt_text]));
}
