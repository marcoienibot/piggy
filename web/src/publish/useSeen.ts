import { useLayoutEffect } from "react";
import type { NamedChannel } from "../channels/useChannels";
import { db, getRow, type Post, type Settings, view } from "../sync/db";
import { inOrder } from "../sync/mutations";
import { isEqual, isReminder, type MediaById, outgoing } from "./content";

/**
 * What the user had in front of them the last time, in the pieces in which the page shows it. Only one
 * tab is open at a time, and another device can change what is in the others.
 */
export type Seen = Map<string, unknown>;

interface Page {
  id: string;
  post: Post;
  /** The version of the server that the post is based on. */
  seq: number;
  media: MediaById;
  channels: NamedChannel[];
  /** The open tab. `null`: the text that the channels share. */
  tab: string | null;
}

/**
 * Notes what is on the page. What was there when it opened counts as seen, but not a text or settings that
 * a channel has for itself if an agent worked on the draft. Nothing else in another tab does: a channel can
 * come from another device or from an agent, and the shared text can change.
 */
export function useSeen(seen: Seen, page: Page) {
  useLayoutEffect(() => note(seen, page));
  return {
    /** Finds a channel that would get something else than what the user saw. */
    findUnseen() {
      const isNew = ({ key, value }: Piece) => !isEqual(seen.get(key), value);
      return page.channels.find((channel) => piecesOf(channel, page).some(isNew))?.id;
    },
    /** For the moment before another tab opens. The last words can still be on their way to the database. */
    leave() {
      inOrder(async () => {
        const row = await getRow(db, "post", page.id);
        const post = view(row);
        // A newer version of the server can have a change that was never on the page.
        if (post && row?.seq === page.seq) {
          note(seen, { ...page, post });
        }
      }).catch(console.error);
    },
  };
}

const OPENED = "opened";

function note(seen: Seen, page: Page) {
  const { post, tab } = page;
  const isFirst = !seen.has(OPENED);
  seen.set(OPENED, true);
  if (tab === null) {
    seen.set(SHARED_TEXT, post.segments);
  }
  for (const channel of page.channels) {
    for (const { key, value, isShown, isUsual } of piecesOf(channel, page)) {
      const isNoNews = isFirst && (isUsual || !post.origin);
      if (isShown || (!seen.has(key) && (isNoNews || key.startsWith(ALT_TEXT)))) {
        seen.set(key, value);
      }
    }
  }
}

/** The user knows what a channel starts with that they add. */
export function noteStart(seen: Seen, channel: NamedChannel, settings: Settings) {
  const key = settingsOf(channel);
  if (!seen.has(key)) {
    seen.set(key, { settings, reminder: isReminder(channel, null) });
  }
}

interface Piece {
  key: string;
  value: unknown;
  isShown: boolean;
  /** Whether nobody chose it for this channel. */
  isUsual: boolean;
}

const SHARED_TEXT = "text";
/** A file and its alt text can arrive after the text that shows it. */
const ALT_TEXT = "alt text ";
const settingsOf = ({ id }: NamedChannel) => `settings ${id}`;

function piecesOf(channel: NamedChannel, { post, media, tab }: Page): Piece[] {
  const { segments, settings, reminder } = outgoing(post, channel);
  const own = post.variants[channel.id];
  const isOpen = tab === channel.id;
  const hasOwnText = Boolean(own?.segments);
  const isTextShown = isOpen || (tab === null && !hasOwnText);
  // The texts of several channels can have the same image, and it has only one alt text.
  const altTexts = segments.flatMap(({ media_ids }) =>
    media_ids.flatMap((id): Piece[] => {
      const file = media.get(id);
      const key = `${ALT_TEXT}${id}`;
      return file ? [{ key, value: file.alt_text, isShown: isTextShown, isUsual: true }] : [];
    }),
  );
  return [
    {
      key: hasOwnText ? `text ${channel.id}` : SHARED_TEXT,
      value: segments,
      isShown: isTextShown,
      isUsual: !hasOwnText,
    },
    {
      key: settingsOf(channel),
      value: { settings, reminder },
      isShown: isOpen,
      isUsual: isEqual(settings, {}) && (own?.reminder ?? null) === null,
    },
    ...altTexts,
  ];
}
