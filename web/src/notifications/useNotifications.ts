import { useEffect } from "react";
import { useNavigate } from "react-router";
import { renewNotifications } from "./push";

/** Keeps the notifications of this browser working, and opens what the user taps. */
export function useNotifications(offline: boolean) {
  const navigate = useNavigate();

  useEffect(() => {
    if (!offline) {
      // The next start tries again.
      renewNotifications().catch(() => {});
    }
  }, [offline]);

  useEffect(() => {
    if (!("serviceWorker" in navigator)) {
      return;
    }
    // The service worker sends this after a tap on a notification.
    const open = ({ data }: MessageEvent) => {
      if (typeof data?.open === "string") {
        navigate(data.open, { replace: data.open === location.pathname });
      }
    };
    navigator.serviceWorker.addEventListener("message", open);
    return () => navigator.serviceWorker.removeEventListener("message", open);
  }, [navigate]);
}
