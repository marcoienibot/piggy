import { useEffect, useState } from "react";
import { registerServiceWorker, reloadIntoUpdate } from "./serviceWorker";

export function UpdateBanner() {
  const [ready, setReady] = useState(false);

  useEffect(() => {
    registerServiceWorker(() => setReady(true)).catch(console.error);
  }, []);

  return (
    <div role="status" className="update">
      {ready && (
        <div className="update-banner">
          A new version of Piggy is ready.
          <button type="button" className="button" onClick={reloadIntoUpdate}>
            Reload
          </button>
        </div>
      )}
    </div>
  );
}
