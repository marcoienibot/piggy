import { useLiveQuery } from "dexie-react-hooks";
import type { NamedChannel } from "../channels/useChannels";
import { db, type Row, rowsOf, view } from "../sync/db";

/** Networks that do not show Piggy what it has published there. */
const WITHOUT_LOOK = ["telegram"];

/** Whether Piggy can find out itself what became of a post that got no clear answer. */
export function canLook({ service, platform }: NamedChannel) {
  return service !== "direct" || !WITHOUT_LOOK.includes(platform);
}

/** Where the user can look instead. A private chat has no address, but its posts have one. */
export function useLinkTo(channel: NamedChannel): string | null {
  const last = useLiveQuery(async () => {
    const deliveries = (await rowsOf(db, "delivery").toArray()) as Row<"delivery">[];
    const known = deliveries.map(view).filter((one) => one?.channel === channel.id && one.url);
    known.sort((a, b) => (a?.published_at ?? 0) - (b?.published_at ?? 0));
    return known.at(-1)?.url;
  }, [channel.id]);
  if (canLook(channel)) {
    return null;
  }
  return channel.handle ? `https://t.me/${channel.handle}` : (last ?? null);
}
