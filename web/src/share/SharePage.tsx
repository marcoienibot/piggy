import { useEffect, useEffectEvent, useState } from "react";
import { useLocation, useNavigate } from "react-router";
import { EmptyPage } from "../EmptyPage";
import { useNotify } from "../Notice";
import { db } from "../sync/db";
import { type Shared, takeShared, textOf } from "./draft";
import { keptShares } from "./kept";

/** Where the share menu of a phone and links from elsewhere lead. It makes a new draft, and opens that instead. */
export function SharePage() {
  const { search } = useLocation();
  const navigate = useNavigate();
  const notify = useNotify();
  const [nothing, setNothing] = useState<Shared>();
  const [error, setError] = useState("");
  const [tries, setTries] = useState(0);

  // biome-ignore lint/correctness/useExhaustiveDependencies: another try does the same again
  useEffect(() => {
    let isOpen = true;
    async function take() {
      await untilVisible();
      if (!isOpen) {
        return;
      }
      try {
        const shared = await takeShared(db, new URLSearchParams(search));
        if (!isOpen) {
          return;
        }
        if (!shared.draft) {
          setNothing(shared);
          return;
        }
        const { draft, problem } = shared;
        // In the place of this page, so that the way back does not lead here.
        navigate(`/drafts/${draft}`, { replace: true, state: problem ? { problem } : null });
        // The draft says why, but that can be below large images.
        notify({
          text: problem
            ? "New draft with a part of what was shared"
            : "New draft with what was shared",
        });
      } catch (error) {
        setError(String(error));
      }
    }
    take();
    return () => {
      isOpen = false;
    };
  }, [search, tries, navigate, notify]);

  if (error) {
    return (
      <EmptyPage title="Not in a draft yet" heading="This browser could not store what was shared">
        It may be out of space. ({error}){" "}
        <button
          type="button"
          className="button"
          onClick={() => {
            setError("");
            setTries(tries + 1);
          }}
        >
          Try again
        </button>
      </EmptyPage>
    );
  }
  if (nothing) {
    return (
      <EmptyPage title="No new draft" heading="Nothing arrived that fits into a draft">
        {nothing.problem ||
          "Piggy takes texts, links, images and videos. If you shared one of these, this browser may be out of space. Make some room, and share it again."}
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

/** Opens what was shared while nobody was signed in, if the app was closed since then. */
export function useOpenShared() {
  const navigate = useNavigate();
  const open = useEffectEvent((id: string) => navigate(`/share?id=${id}`));
  useEffect(() => {
    // The page for it does that itself.
    if (location.pathname !== "/share") {
      keptShares()
        .then((kept) => {
          const newest = kept.at(-1);
          if (newest) {
            open(newest);
          }
        })
        .catch(console.error);
    }
  }, []);
}

/** Whether there will be a draft after somebody signs in. */
export function useIsShared() {
  const [isShared, setShared] = useState(false);
  useEffect(() => {
    const isLink = location.pathname === "/share" && textOf(new URLSearchParams(location.search));
    keptShares()
      .then((kept) => setShared(Boolean(isLink) || kept.length > 0))
      .catch(console.error);
  }, []);
  return isShared;
}
