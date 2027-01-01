import { useEffect, useEffectEvent, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { EmptyPage } from "../EmptyPage";
import { useNotify } from "../Notice";
import { db } from "../sync/db";
import { newId } from "../sync/ids";
import { type Taken, takeShared, textOf } from "./draft";
import { forgetShare, keptShares, markSeen } from "./kept";

/** Where the share menu of a phone and links from elsewhere lead. It makes a new draft, and opens that instead. */
export function SharePage() {
  const { search, state } = useLocation();
  const navigate = useNavigate();
  const notify = useNotify();
  /** What was shared, if nothing of it is in a draft. */
  const [failed, setFailed] = useState<Taken[]>();
  const kept = new URLSearchParams(search).get("id");
  /** A link gets one here, and not in its address: that is what another website can write. */
  const id: string | undefined = kept || state?.id;

  useEffect(() => {
    if (!id) {
      navigate({ search }, { replace: true, state: { id: newId() } });
      return;
    }
    const page = new AbortController();
    async function take(id: string) {
      await untilVisible();
      const all = await takeShared(db, id, kept ? null : new URLSearchParams(search), page.signal);
      if (page.signal.aborted) {
        return;
      }
      const drafts = all.filter(({ result }) => result === "draft");
      const newest = drafts.at(-1);
      // A link is nowhere but in this address, so the page has to stay until it is stored.
      const isLinkWaiting = !kept && all.some((one) => one.id === id && one.result === "waiting");
      if (!newest || isLinkWaiting) {
        setFailed(all.filter(({ result }) => result !== "draft"));
        return;
      }
      // In the place of this page, so that the way back does not lead here.
      navigate(`/drafts/${newest.id}`, { replace: true });
      // Each draft says what is missing in it, but that can be below large images.
      const isPart = drafts.some(({ problem }) => problem);
      notify({
        text: `${drafts.length > 1 ? `${drafts.length} new drafts` : "New draft"} with ${isPart ? "a part of " : ""}what was shared`,
      });
      for (const { result, problem } of all.filter(({ result }) => result !== "draft")) {
        notify({
          text: `${result === "waiting" ? "This browser could not store another share yet." : "Another share made no draft."} ${problem}`,
        });
      }
    }
    take(id);
    return () => page.abort();
  }, [id, kept, search, navigate, notify]);

  if (failed) {
    const waiting = failed.filter(({ result }) => result === "waiting").map(({ id }) => id);
    const newest = waiting.at(-1);
    const problem = failed.map(({ problem }) => problem).join(" ");
    if (!newest) {
      return (
        <EmptyPage title="No new draft" heading="Nothing arrived that fits into a draft">
          {problem}
        </EmptyPage>
      );
    }
    // The page of one that can still work. The others are forgotten.
    const tryAgain = () =>
      navigate({ search: newest === id ? search : `?id=${newest}` }, { replace: true, state });
    async function forget() {
      await Promise.all(waiting.map(forgetShare)).catch(console.error);
      navigate("/drafts", { replace: true });
    }
    return (
      <EmptyPage
        title="Not in a draft yet"
        heading="This browser could not store what was shared"
        actions={
          <>
            <button type="button" className="button" onClick={tryAgain}>
              Try again
            </button>
            <button type="button" className="button secondary" onClick={forget}>
              {waiting.length > 1 ? `Delete all ${waiting.length} shares` : "Delete it"}
            </button>
          </>
        }
      >
        {problem}
      </EmptyPage>
    );
  }
  // It only shows if this takes a while, as with a long video.
  return <p className="loading">Making a draft…</p>;
}

/**
 * Browsers can load a page before anybody opens it, and a website can open one in the background. That must not make
 * drafts that the user does not see.
 */
function untilVisible(): Promise<void> {
  return new Promise((resolve) => {
    const check = () => {
      if (document.visibilityState === "visible") {
        document.removeEventListener("visibilitychange", check);
        resolve();
      }
    };
    document.addEventListener("visibilitychange", check);
    check();
  });
}

/**
 * Notes that the user had the page of a share in front of them, whatever it shows: nobody may be signed in, or the server
 * may be out of reach.
 */
export function useSeeShare() {
  useEffect(() => {
    seeShare().catch(console.error);
  }, []);
}

async function seeShare() {
  const id = new URLSearchParams(location.search).get("id");
  if (id && location.pathname === "/share") {
    await untilVisible();
    await markSeen(id);
  }
}

/** Opens what was shared while nobody was signed in, if the app was closed since then. */
export function useOpenShared() {
  const navigate = useNavigate();
  const open = useEffectEvent((id: string) => navigate(`/share?id=${id}`));
  useEffect(() => {
    // The page for it does that itself.
    if (location.pathname !== "/share") {
      keptShares().then((kept) => {
        const newest = kept.at(-1);
        if (newest) {
          open(newest);
        }
      });
    }
  }, []);
}

/** Whether there will be a draft after somebody signs in. */
export function useIsShared() {
  const [isShared, setShared] = useState(false);
  useEffect(() => {
    const isLink = location.pathname === "/share" && textOf(new URLSearchParams(location.search));
    seeShare()
      .then(keptShares)
      .then((kept) => setShared(Boolean(isLink) || kept.length > 0))
      .catch(console.error);
  }, []);
  return isShared;
}
