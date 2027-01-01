import { type ReactNode, useEffect, useRef, useState } from "react";
import { Link } from "react-router";
import { LISTS, type List } from "../publish/lists";
import { queryOf, type useSearch } from "./useSearch";

/** How long the user does not type before a screen reader says how many posts there are. */
const PAUSE_MS = 1_000;

const NOUNS: Record<List, string> = {
  drafts: "draft",
  scheduled: "scheduled post",
  published: "published post",
};

/** The field above a list of posts. `children` is what it found. */
export function Search(props: ReturnType<typeof useSearch> & { children: ReactNode }) {
  const { list, all, text, setText, found, children } = props;
  const field = useRef<HTMLInputElement>(null);
  // "Scheduled" can have free times and no post to search. Once the field is there, it stays: it can have the focus.
  const [hasField, setHasField] = useState(false);
  if (!hasField && (all?.length || text)) {
    setHasField(true);
  }
  const label = `Search ${NOUNS[list]}s`;
  const others = LISTS.filter((other) => other !== list && found && found[other].length > 0);
  return (
    <>
      {hasField && (
        <input
          ref={field}
          type="search"
          aria-label={label}
          placeholder={label}
          value={text}
          onChange={({ target }) => setText(target.value)}
        />
      )}
      <p role="status" className="visually-hidden">
        {found && <Later key={text} text={`${amountOf(list, found[list].length)} found`} />}
      </p>
      {found?.[list].length === 0 ? (
        <div className="empty">
          <h2>{amountOf(list, 0)} found</h2>
          <p>Piggy looks for posts that have all of these words.</p>
          <button
            type="button"
            className="button secondary"
            onClick={() => {
              setText("");
              field.current?.focus();
            }}
          >
            Clear search
          </button>
        </div>
      ) : (
        children
      )}
      {found && others.length > 0 && (
        <p className="actions">
          <span className="muted">On other pages:</span>
          {others.map((other) => (
            <Link key={other} className="post-link" to={`/${other}?${queryOf(text)}`}>
              {amountOf(other, found[other].length)}
            </Link>
          ))}
        </p>
      )}
    </>
  );
}

function amountOf(list: List, count: number) {
  return `${count || "No"} ${NOUNS[list]}${count === 1 ? "" : "s"}`;
}

function Later({ text }: { text: string }) {
  const [isDue, setIsDue] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setIsDue(true), PAUSE_MS);
    return () => clearTimeout(timer);
  }, []);
  return isDue ? text : null;
}
