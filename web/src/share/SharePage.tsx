import { useEffect, useEffectEvent, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { EmptyPage } from "../EmptyPage";
import { useNotify } from "../Notice";
import { db } from "../sync/db";
import { type Shared, takeShared, textOf } from "./draft";
import { keptShares, markSeen } from "./kept";

/** Where the share menu of a phone and links from elsewhere lead. It makes a new draft, and opens that instead. */
export function SharePage() {
  const { search } = useLocation();
  const navigate = useNavigate();
  const notify = useNotify();
  /** What was shared, if nothing of it is in a draft. */
  const [failed, setFailed] = useState<Shared[]>();
  const [tries, setTries] = useState(0);

  // biome-ignore lint/correctness/useExhaustiveDependencies: another try does the same again
  useEffect(() => {
    let isOpen = true;
    async function take() {
      await untilVisible();
      const all = isOpen ? await takeShared(db, new URLSearchParams(search)) : [];
      if (!isOpen) {
        return;
      }
      const started = all.filter(({ draft }) => draft);
      const newest = started.at(-1);
      if (!newest) {
        setFailed(all);
        return;
      }
      // In the place of this page, so that the way back does not lead here.
      navigate(`/drafts/${newest.draft}`, { replace: true });
      // Each draft says what is missing in it, but that can be below large images.
      const isPart = started.some(({ problem }) => problem);
      notify({
        text: `${started.length > 1 ? `${started.length} new drafts` : "New draft"} with ${isPart ? "a part of " : ""}what was shared`,
      });
      for (const { problem, isWaiting } of all.filter(({ draft }) => !draft)) {
        notify({
          text: `${isWaiting ? "This browser could not store another share yet." : "Another share made no draft."} ${problem}`,
        });
      }
    }
    take();
    return () => {
      isOpen = false;
    };
  }, [search, tries, navigate, notify]);

  if (failed) {
    const isWaiting = failed.some(({ isWaiting }) => isWaiting);
    return (
      <EmptyPage
        title={isWaiting ? "Not in a draft yet" : "No new draft"}
        heading={
          isWaiting
            ? "This browser could not store what was shared"
            : "Nothing arrived that fits into a draft"
        }
      >
        {failed.map(({ problem }) => problem).join(" ")}{" "}
        {isWaiting && (
          <button
            type="button"
            className="button"
            onClick={() => {
              setFailed(undefined);
              setTries(tries + 1);
            }}
          >
            Try again
          </button>
        )}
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
