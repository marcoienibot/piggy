import { useLiveQuery } from "dexie-react-hooks";
import type { NamedChannel } from "../channels/useChannels";
import { useRules } from "../rules/useRules";
import { db, type Row, rowsOf, view } from "../sync/db";

/** The posts of a private chat, which only its members can open. */
const PRIVATE = "https://t.me/c/";

/** Whether Piggy can find out itself what became of a post that got no clear answer. */
export function useCanLook({ service, platform }: NamedChannel): boolean {
  return useRules().rules?.find(service, platform)?.shows_posts ?? true;
}

/** Where the user can look instead. A private chat has no address, but its posts have one. */
export function useLinkTo(channel: NamedChannel): string | null {
  const isAsked = !useCanLook(channel);
  const isPrivate = isAsked && !channel.handle;
  const last = useLiveQuery(async () => {
    if (!isPrivate) {
      return null;
    }
    const deliveries = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
    // The others are from before the chat was private.
    const known = deliveries
      .map(view)
      .filter((one) => one?.channel === channel.id && one.url?.startsWith(PRIVATE));
    known.sort((a, b) => (a?.published_at ?? 0) - (b?.published_at ?? 0));
    return known.at(-1)?.url;
  }, [channel.id, isPrivate]);
  return isAsked && channel.handle ? `https://t.me/${channel.handle}` : (last ?? null);
}
