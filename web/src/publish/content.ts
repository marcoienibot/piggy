import type { NamedChannel } from "../channels/useChannels";
import type { Problem, Rules, RulesPost } from "../rules/useRules";
import type { Channel, Content, Media, Post, Publish, Segment, Settings } from "../sync/db";

/** A post as one channel gets it. */
export interface Outgoing {
  segments: Segment[];
  settings: Settings;
  reminder: boolean;
}

export function outgoing(post: Post, channel: NamedChannel): Outgoing {
  const variant = post.variants[channel.id];
  return {
    segments: variant?.segments ?? post.segments,
    settings: variant?.settings ?? {},
    reminder: isReminder(channel, variant?.reminder ?? null),
  };
}

export function isReminder(channel: Channel, choice: boolean | null) {
  switch (channel.reminders) {
    case "always":
      return true;
    case "never":
      return false;
    case "choice":
      return choice ?? channel.default_reminder;
  }
}

export type MediaById = Map<string, Media>;

/** What the rules have to know. Files that are not known here yet are left out. */
export function forRules(channel: Channel, post: Outgoing, media: MediaById): RulesPost {
  return {
    service: channel.service,
    platform: channel.platform,
    segments: post.segments.map(({ text, media_ids }) => ({
      text,
      media: media_ids.flatMap((id) => {
        const file = media.get(id);
        return file ? [ruleMedia(file)] : [];
      }),
    })),
    settings: post.settings,
    reported_limit: channel.text_limit ?? undefined,
    reminder: post.reminder,
  };
}

function ruleMedia({ mime, size, width, height, alt_text }: Media) {
  return {
    mime,
    bytes: size,
    width: width ?? undefined,
    height: height ?? undefined,
    alt_text,
  };
}

/** Finds the same problems as the server does before it publishes. */
export function checkFor(
  rules: Rules,
  channel: Channel,
  post: Outgoing,
  media: MediaById,
): Problem[] {
  const checked = forRules(channel, post, media);
  return rules.check({ ...checked, settings: rules.clean(checked) }).problems;
}

export function withAltTexts(segments: Segment[], media: MediaById): Content["segments"] {
  return segments.map(({ id, text, media_ids }) => ({
    id,
    text,
    media: media_ids.map((id) => ({ id, alt_text: media.get(id)?.alt_text ?? "" })),
  }));
}

/** Exactly what the server is asked to publish. */
export function contentOf(
  rules: Rules,
  channel: Channel,
  post: Outgoing,
  media: MediaById,
): Content {
  return {
    segments: withAltTexts(post.segments, media),
    settings: rules.clean(forRules(channel, post, media)),
  };
}

/**
 * The files with the alt texts that these had, where the AI wrote another one since then. The server does not
 * publish that one, and drops it. So it is not a change that the user has to know about.
 */
export function withoutNewsOfAi(media: MediaById, contents: Content[]): MediaById {
  const files = contents.flatMap(({ segments }) => segments.flatMap(({ media }) => media));
  const seen = new Map(files.map(({ id, alt_text }) => [id, alt_text]));
  return new Map(
    [...media].map(([id, file]) => {
      const alt_text = file.alt_source === "user" ? file.alt_text : seen.get(id);
      return [id, { ...file, alt_text: alt_text ?? file.alt_text }];
    }),
  );
}

/** Whether the channel would get something else now than what it got, or was asked to get. */
export function isChanged(
  rules: Rules,
  channel: NamedChannel,
  post: Post,
  media: MediaById,
  before: { content: Content; reminder: boolean },
) {
  const now = outgoing(post, channel);
  return (
    now.reminder !== before.reminder ||
    !isEqual(contentOf(rules, channel, now, media), before.content)
  );
}

export function deliveryFor(
  rules: Rules,
  channel: NamedChannel,
  post: Outgoing,
  media: MediaById,
): Publish["deliveries"][number] {
  const { reminder } = post;
  return { channel: channel.id, ...contentOf(rules, channel, post, media), reminder };
}

/** Like comparing the JSON, but objects can have their keys in any order. */
export function isEqual(a: unknown, b: unknown): boolean {
  if (typeof a !== "object" || typeof b !== "object" || !a || !b) {
    return a === b;
  }
  const [mine, others] = [Object.entries(a), new Map(Object.entries(b))];
  return (
    Array.isArray(a) === Array.isArray(b) &&
    mine.length === others.size &&
    mine.every(([key, value]) => others.has(key) && isEqual(value, others.get(key)))
  );
}

export function isBlank(segments: Segment[]) {
  return segments.every(({ text, media_ids }) => !text.trim() && media_ids.length === 0);
}
