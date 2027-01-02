import { useLayoutEffect, useRef } from "react";
import type { NamedChannel } from "../channels/useChannels";
import type { PostRules } from "../people/people";
import type { Rules } from "../rules/useRules";
import { db, getRow, type Post, type Segment, type Settings, view } from "../sync/db";
import { inOrder } from "../sync/mutations";
import { isEqual } from "../sync/segments";
import { contentOf, draftFor, isReminder, type MediaById, type Outgoing } from "./content";

/**
 * What the user had in front of them the last time, in the pieces in which the page shows it. Only one
 * tab is open at a time, and another device can change what is in the others.
 */
export type Seen = Map<string, unknown>;

interface Page {
  id: string;
  post: Post;
  /** Not before the first word, or while a post is still on its way to this browser. */
  isThere: boolean;
  /** Of the row that the post is from. */
  version: number;
  media: MediaById;
  rules?: PostRules;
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
  /** The version in which `leave` found something new under a key. */
  const changed = useRef(new Map<string, number>());
  useLayoutEffect(() => {
    // For a moment, the page can still show what was there before the last words of the user.
    const newer = [...seen].filter(([key]) => (changed.current.get(key) ?? 0) > page.version);
    note(seen, page);
    for (const [key, value] of newer) {
      seen.set(key, value);
    }
  });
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
        // What came from elsewhere since then was never on the page, and neither was what the user has just uncovered.
        if (row && post && (row.news ?? 0) <= page.version && !uncovers(page, post)) {
          const before = new Map(seen);
          note(seen, { ...page, post });
          for (const [key, value] of seen) {
            if (!isEqual(before.get(key), value)) {
              changed.current.set(key, row.version);
            }
          }
        }
      }).catch(console.error);
    },
  };
}

/**
 * Whether the open channel would get something in this version that it had before, but that the page did not show: the
 * shared text, or settings that meant nothing, for example because of an image or of the type of the post.
 */
function uncovers({ post: shown, media, rules, channels, tab }: Page, post: Post) {
  const channel = channels.find(({ id }) => id === tab);
  if (!channel) {
    return false;
  }
  const before = shown.variants[channel.id];
  if (before?.segments && !post.variants[channel.id]?.segments) {
    return true;
  }
  const countsIn = (post: Post) =>
    rules && whatCounts(rules, channel, draftFor(post, channel), media).settings;
  return hasHidden(before?.settings, countsIn(shown), countsIn(post));
}

/** Whether something in `now` is as it was `before`, but was not `shown`. */
function hasHidden(before: unknown, shown: unknown, now: unknown): boolean {
  if (typeof now !== "object" || !now) {
    return now === before && now !== shown;
  }
  const [inBefore, inShown] = [before, shown].map((value) => new Map(Object.entries(value ?? {})));
  return Object.entries(now).some(([key, value]) =>
    hasHidden(inBefore?.get(key), inShown?.get(key), value),
  );
}

function note(seen: Seen, page: Page) {
  const { post, isThere, media, tab, rules } = page;
  if (tab === null) {
    seen.set(SHARED_TEXT, post.segments);
    for (const [key, value] of altTextsOf(post.segments, media)) {
      seen.set(key, value);
    }
  }
  for (const channel of page.channels) {
    for (const { key, value, isShown, isUsual, group } of piecesOf(channel, page)) {
      const isNoNews = !seen.has(group) && (isUsual || !post.origin);
      if (isShown || (!seen.has(key) && (isNoNews || group === "alt texts"))) {
        seen.set(key, value);
      }
    }
  }
  if (isThere) {
    seen.set("texts", true);
  }
  if (isThere && rules) {
    seen.set("settings", true);
  }
}

/**
 * The user ticked a channel, or took it out, on this page. They know the shared text, and what a channel
 * starts with is no news to them. What it had before can be. If it takes over the settings of another channel, they
 * are as new as they were there, and what only this account has, such as its board, is news.
 */
export function noteChoice(
  seen: Seen,
  { post, media, rules }: Pick<Page, "post" | "media" | "rules">,
  channel: NamedChannel,
  start: Settings | null,
  from?: NamedChannel,
) {
  seen.set(choiceOf(channel), start !== null);
  if (!start) {
    return;
  }
  const before = post.variants[channel.id];
  if (!before?.segments) {
    seen.set(textOf(channel), seen.get(SHARED_TEXT));
    if (rules) {
      seen.set(peopleOf(channel), peopleIn(rules, channel, post.segments));
    }
  }
  if (rules && !(before && seen.has(settingsOf(channel)))) {
    const reminder = isReminder(channel, null);
    const sent = { segments: post.segments, settings: start, reminder };
    seen.set(settingsOf(channel), whatCounts(rules, channel, sent, media));
  }
  if (from) {
    seen.set(settingsOf(channel), seen.get(settingsOf(from)));
  }
}

interface Piece {
  key: string;
  value: unknown;
  isShown: boolean;
  /** Whether nobody chose it for this channel. */
  isUsual: boolean;
  /**
   * The first time, there is nothing to compare it with. The settings, and who the names in the texts are, come later
   * than the texts, because the page has to load the rules first. A file and its alt text can always arrive late.
   */
  group: "texts" | "settings" | "alt texts";
}

const SHARED_TEXT = "text";
const choiceOf = ({ id }: NamedChannel) => `choice ${id}`;
const textOf = ({ id }: NamedChannel) => `text ${id}`;
const peopleOf = ({ id }: NamedChannel) => `people ${id}`;
const settingsOf = ({ id }: NamedChannel) => `settings ${id}`;

function piecesOf(channel: NamedChannel, { post, media, rules, tab }: Page): Piece[] {
  const sent = draftFor(post, channel);
  const own = post.variants[channel.id];
  const isOpen = tab === channel.id;
  const isTextShown = isOpen || (tab === null && !own?.segments);
  const pieces: Piece[] = [
    { key: choiceOf(channel), value: true, isShown: isOpen, isUsual: true, group: "texts" },
    {
      key: textOf(channel),
      value: sent.segments,
      isShown: isTextShown,
      isUsual: !own?.segments,
      group: "texts",
    },
  ];
  for (const [key, value] of altTextsOf(sent.segments, media)) {
    pieces.push({ key, value, isShown: isTextShown, isUsual: true, group: "alt texts" });
  }
  if (rules) {
    const value = whatCounts(rules, channel, sent, media);
    const isUsual = isEqual(value.settings, {}) && (own?.reminder ?? null) === null;
    const key = settingsOf(channel);
    pieces.push({ key, value, isShown: isOpen, isUsual, group: "settings" });
    pieces.push({
      key: peopleOf(channel),
      value: peopleIn(rules, channel, sent.segments),
      isShown: isTextShown,
      isUsual: !own?.segments,
      group: "settings",
    });
  }
  return pieces;
}

/** What the channel gets for each name, which can change while the text stays the same. */
function peopleIn(rules: PostRules, { platform }: NamedChannel, segments: Segment[]) {
  return segments.flatMap(({ text }) =>
    rules.writeOut(text, platform).people.map(({ name, text }) => [name, text]),
  );
}

/** Without the settings that mean nothing now, because the form does not show them either. */
function whatCounts(rules: Rules, channel: NamedChannel, sent: Outgoing, media: MediaById) {
  return {
    settings: contentOf(rules, channel, sent, media).settings,
    reminder: sent.reminder,
  };
}

/** The texts of several channels can have the same image, and it has only one alt text. */
function altTextsOf(segments: Segment[], media: MediaById): [key: string, value: string][] {
  return segments.flatMap(({ media_ids }) =>
    media_ids.flatMap((id): [string, string][] => {
      const file = media.get(id);
      return file ? [[`alt text ${id}`, file.alt_text]] : [];
    }),
  );
}
