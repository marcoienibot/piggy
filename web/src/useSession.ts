import { useCallback, useEffect, useRef, useState } from "react";
import { getSession, type SessionState } from "./api";

/**
 * Remembers that this browser was signed in, so that the app opens without a server.
 * The session cookie itself cannot be read from here.
 */
const REMEMBERED = "piggy.signed-in";

const RETRY_MS = 30_000;

export function useSession() {
  const [state, setState] = useState<SessionState | "loading" | "unreachable">(() =>
    localStorage.getItem(REMEMBERED) ? "signed_in" : "loading",
  );
  const [offline, setOffline] = useState(false);
  const latestCheck = useRef(0);

  const update = useCallback((next: SessionState) => {
    // Drops the answer of a check that started before this change.
    latestCheck.current++;
    try {
      if (next === "signed_in") {
        localStorage.setItem(REMEMBERED, "1");
      } else {
        localStorage.removeItem(REMEMBERED);
      }
    } catch {
      // The storage is full. Everything works, except opening the app offline.
    }
    setState(next);
    setOffline(false);
  }, []);

  const check = useCallback(async () => {
    const id = ++latestCheck.current;
    const answer = await getSession().catch(() => null);
    if (id !== latestCheck.current) {
      return;
    }
    if (answer) {
      update(answer);
    } else {
      // Only an answer from the server may end a session.
      setState((current) => (current === "loading" ? "unreachable" : current));
      setOffline(true);
    }
  }, [update]);

  useEffect(() => {
    const onVisible = () => {
      if (document.visibilityState === "visible") {
        check();
      }
    };
    // Another tab signed in or out. Ask the server instead of copying the value: writing it back
    // could make two tabs answer each other forever.
    const onStorage = (event: StorageEvent) => {
      if (event.key === REMEMBERED) {
        check();
      }
    };
    check();
    window.addEventListener("online", check);
    window.addEventListener("offline", check);
    window.addEventListener("storage", onStorage);
    document.addEventListener("visibilitychange", onVisible);
    return () => {
      window.removeEventListener("online", check);
      window.removeEventListener("offline", check);
      window.removeEventListener("storage", onStorage);
      document.removeEventListener("visibilitychange", onVisible);
    };
  }, [check]);

  useEffect(() => {
    if (offline) {
      const timer = setInterval(check, RETRY_MS);
      return () => clearInterval(timer);
    }
  }, [offline, check]);

  return { state, offline, check, update };
}
