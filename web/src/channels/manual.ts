import type { Channel } from "../sync/db";

/** The user publishes there by hand. Piggy gets the post ready, and tells them when it is time. */
export function isManual({ service, reminders }: Pick<Channel, "service" | "reminders">) {
  return service === "direct" && reminders === "always";
}

/** Where the user can do that, and the page on which they start a post. Keep in step with crates/rules/src/catalog.rs. */
export const MANUAL_NETWORKS = [
  { id: "linkedin", name: "LinkedIn", address: "https://www.linkedin.com/feed/" },
  { id: "x", name: "X", address: "https://x.com/compose/post" },
  { id: "instagram", name: "Instagram", address: "https://www.instagram.com/" },
] as const;
