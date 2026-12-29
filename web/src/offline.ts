import { createContext, use } from "react";

/** Whether Piggy cannot be reached now. Everything waits in the browser then. */
export const OfflineContext = createContext(false);

export function useOffline() {
  return use(OfflineContext);
}
