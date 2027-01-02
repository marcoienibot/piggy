import { useLayoutEffect, useMemo, useRef } from "react";
import { useLocation, useNavigationType } from "react-router";
import { newId } from "./sync/ids";
import { usePageTitle } from "./usePageTitle";

/** Where the user was on a page with a list. */
interface Place {
  /** Of the page in the history. */
  key: string;
  y: number;
  /** The address that the user went to from there. */
  next: string;
}

const PLACES = "piggy.places";
const MAX_PLACES = 50;

// The router gives a page a key when a link leads there. All pages that are opened by their address would share one, and
// with it the place of the last one.
if (history.state === null) {
  history.replaceState({ key: newId() }, "");
}

/** They are stored, because phones unload an app that is in the background. */
function readPlaces(): Place[] {
  try {
    return JSON.parse(sessionStorage.getItem(PLACES) ?? "[]");
  } catch {
    return [];
  }
}

function storePlace(key: string) {
  const others = readPlaces().filter((place) => place.key !== key);
  const places = [...others, { key, y: scrollY, next: location.href }];
  try {
    sessionStorage.setItem(PLACES, JSON.stringify(places.slice(-MAX_PLACES)));
  } catch {
    // Without it, the way back leads to the top.
  }
}

/**
 * Takes the focus when its page opens, so that screen readers announce the new page. A page with a long list says with
 * `isReady` when it is there: the browser goes back to a page before that, and cannot find the old place.
 */
export function PageHeading(props: {
  title: string;
  /** Tells pages with the same title apart where the page itself does not have to say it. */
  part?: string;
  isReady?: boolean;
}) {
  const { title, part, isReady = false } = props;
  usePageTitle(part ? `${title}: ${part}` : title);
  const heading = useRef<HTMLHeadingElement>(null);
  const { key } = useLocation();
  const isBack = useNavigationType() === "POP";
  const place = useMemo(
    () => (isBack ? readPlaces().find((place) => place.key === key) : undefined),
    [isBack, key],
  );

  // biome-ignore lint/correctness/useExhaustiveDependencies: a new title means a new page
  useLayoutEffect(() => heading.current?.focus({ preventScroll: place !== undefined }), [title]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `place` is only for the moment when the list appears
  useLayoutEffect(() => {
    if (!isReady) {
      return;
    }
    if (place) {
      scrollTo(0, place.y);
      const links = [...(heading.current?.closest("main")?.querySelectorAll("a") ?? [])];
      // It can be somewhere else by now, for example at the top after an edit. Then the browser scrolls there.
      links.find(({ href }) => href === place.next)?.focus();
    }
    const store = () => storePlace(key);
    // Also when the app goes into the background.
    document.addEventListener("visibilitychange", store);
    return () => {
      document.removeEventListener("visibilitychange", store);
      store();
    };
  }, [isReady, key]);
  return (
    <h1 ref={heading} tabIndex={-1}>
      {title}
      {part && <span className="visually-hidden">: {part}</span>}
    </h1>
  );
}
