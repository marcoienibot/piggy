import type { Channel } from "../sync/db";

/** The user publishes there by hand. Piggy gets the post ready, and tells them when it is time. */
export function isManual({ service, reminders }: Pick<Channel, "service" | "reminders">) {
  return service === "direct" && reminders === "always";
}

export interface ManualNetwork {
  id: string;
  name: string;
  /** The page on which they start a post. */
  address: string;
  /** What starts the post with the `text` of the address. */
  filledBy?: "website" | "website and app";
}

/** Where the user can do that. Keep in step with crates/rules/src/catalog.rs. */
export const MANUAL_NETWORKS: readonly [ManualNetwork, ...ManualNetwork[]] = [
  {
    id: "linkedin",
    name: "LinkedIn",
    // Not documented. The app takes this link away from the browser, and only shows the feed.
    address: "https://www.linkedin.com/feed/?shareActive=true",
    filledBy: "website",
  },
  {
    id: "x",
    name: "X",
    // https://docs.x.com/x-for-websites/post-button/guides/web-intent
    address: "https://x.com/intent/tweet",
    filledBy: "website and app",
  },
  { id: "instagram", name: "Instagram", address: "https://www.instagram.com/" },
];

/**
 * LinkedIn has an error page for more than 30,000 characters. Without a login, it first goes to an address that has this
 * one in it, and is up to two thirds longer. X stops between 15,000 and 18,000.
 */
const LONGEST_ADDRESS = 14_000;

/** The page on which the user starts a post, with the text in it if the network and the length allow that. */
export function pageFor({ address, filledBy }: ManualNetwork, text: string) {
  if (!filledBy || !text.trim()) {
    return address;
  }
  const url = new URL(address);
  url.searchParams.set("text", text);
  // Not everybody reads a plus as a space. One in the text is `%2B` here.
  const filled = url.href.replaceAll("+", "%20");
  return filled.length > LONGEST_ADDRESS ? address : filled;
}
