import { useLayoutEffect } from "react";
import type { NamedChannel } from "../channels/useChannels";
import type { Rules } from "../rules/useRules";
import { db, getRow, type Post, type Settings, type Variant, view } from "../sync/db";
import { inOrder } from "../sync/mutations";
import { isEqual, type MediaById, outgoing } from "./content";
import { initialSettings } from "./settings/fields";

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
  rules?: Rules;
  channels: NamedChannel[];
  /** The open tab. `null`: the text that the channels share. */
  tab: string | null;
}

/**
 * Notes what is on the page. What appears there for the first time counts as seen, but not a text or
 * settings that a channel brings with it after the page opened, or that an agent wrote.
 */
export function useSeen(seen: Seen, page: Page) {
  useLayoutEffect(() => note(seen, page));
  return {
    /** Finds a channel that would get something else than what the user saw. */
    findUnseen() {
      const isNew = ([key, value]: Piece) => !isEqual(seen.get(key), value);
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

/** The channels that the post had when the page opened. */
const OPENED = "opened";

function note(seen: Seen, page: Page) {
  const isNews = seen.has(OPENED) || Boolean(page.post.origin);
  const opened = (seen.get(OPENED) ?? page.channels.map(({ id }) => id)) as string[];
  seen.set(OPENED, opened);
  for (const channel of page.channels) {
    // The user did not add this one here, so an agent can have chosen even the usual settings.
    const start = opened.includes(channel.id) ? {} : initialSettings(page.rules, channel);
    for (const [key, value, isShown] of piecesOf(channel, page)) {
      if (
        isShown ||
        !(seen.has(key) || (isNews && isBroughtAlong(key, channel, page.post, start)))
      ) {
        seen.set(key, value);
      }
    }
  }
}

/** Whether it is more than what a channel starts with. */
function isBroughtAlong(key: string, channel: NamedChannel, post: Post, start: Settings) {
  const { segments, settings, reminder } = post.variants[channel.id] ?? NO_VARIANT;
  switch (key) {
    case textOf(channel):
      return segments !== null;
    case settingsOf(channel):
      return reminder !== null || !isEqual(settings, start);
    default:
      return false;
  }
}

const NO_VARIANT: Variant = { segments: null, settings: {}, reminder: null };

const textOf = ({ id }: NamedChannel) => `text ${id}`;
const settingsOf = ({ id }: NamedChannel) => `settings ${id}`;

type Piece = [key: string, value: unknown, isShown: boolean];

function piecesOf(channel: NamedChannel, { post, media, tab }: Page): Piece[] {
  const { segments, settings, reminder } = outgoing(post, channel);
  const isOpen = tab === channel.id;
  const isTextShown = isOpen || (tab === null && !post.variants[channel.id]?.segments);
  // The texts of several channels can have the same image, and it has only one alt text.
  const altTexts = segments.flatMap(({ media_ids }) =>
    media_ids.flatMap((id): Piece[] => {
      const file = media.get(id);
      return file ? [[`alt text ${id}`, file.alt_text, isTextShown]] : [];
    }),
  );
  return [
    [textOf(channel), segments, isTextShown],
    [settingsOf(channel), { settings, reminder }, isOpen],
    ...altTexts,
  ];
}
