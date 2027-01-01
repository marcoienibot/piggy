/** What the server sends when a post needs the user, see notify.rs. */
interface Message {
  title: string;
  body: string;
  /** A later notification with the same one replaces this. */
  tag: string;
  /** The page that it opens. */
  path: string;
}

const UNREADABLE: Message = {
  title: "A post needs you",
  body: "Open Piggy to see which one.",
  tag: "piggy",
  path: "/scheduled",
};

/** Always returns something, because browsers want to see a notification for every message. */
export function readMessage(text = ""): Message {
  try {
    return { ...UNREADABLE, ...JSON.parse(text) };
  } catch {
    return UNREADABLE;
  }
}
