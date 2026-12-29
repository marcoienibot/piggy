const LOCK = "piggy-sync";

/**
 * Runs `work` in one tab of this browser at a time, until `stop`. The tab the user looks at takes over,
 * because phones freeze tabs in the background, together with the lock they hold.
 */
export async function runInOneTab(
  work: (signal: AbortSignal) => Promise<void>,
  stop: AbortSignal,
  page: Pick<Document, "visibilityState" | "addEventListener"> = document,
) {
  let isLeading = false;
  let leaveLine = new AbortController();
  let steal = page.visibilityState === "visible";
  const onVisible = () => {
    if (page.visibilityState === "visible" && !isLeading) {
      steal = true;
      leaveLine.abort();
    }
  };
  page.addEventListener("visibilitychange", onVisible, { signal: stop });

  while (!stop.aborted) {
    const lost = new AbortController();
    leaveLine = new AbortController();
    const options = steal ? { steal } : { signal: AbortSignal.any([stop, leaveLine.signal]) };
    steal = false;
    try {
      await navigator.locks.request(LOCK, options, async () => {
        isLeading = true;
        await work(AbortSignal.any([stop, lost.signal]));
      });
    } catch (error) {
      // An AbortError means that another tab took the lock, or that this one left the line.
      if (!(error instanceof DOMException && error.name === "AbortError")) {
        throw error;
      }
    }
    lost.abort();
    isLeading = false;
  }
}
