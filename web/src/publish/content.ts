import type { NamedChannel } from "../channels/useChannels";
import type { PostRules } from "../people/people";
import type { Problem, Rules, RulesPost } from "../rules/useRules";
import type { Channel, Content, Media, Post, Publish, Segment, Settings } from "../sync/db";
import { isEqual } from "../sync/segments";

/** A post as one channel gets it. */
export interface Outgoing {
  segments: Segment[];
  settings: Settings;
  reminder: boolean;
}

/** What the user sees and edits for a channel, with the names of the address book as they are. */
export function draftFor(post: Post, channel: NamedChannel): Outgoing {
  const variant = post.variants[channel.id];
  return {
    segments: variant?.segments ?? post.segments,
    settings: variant?.settings ?? {},
    reminder: isReminder(channel, variant?.reminder ?? null),
  };
}

/** What the channel gets. The server writes out the names in the same way, and publishes only if it is the same text. */
export function outgoing(rules: PostRules, post: Post, channel: NamedChannel): Outgoing {
  const draft = draftFor(post, channel);
  const segments = draft.segments.map((segment) => ({
    ...segment,
    text: rules.writeOut(segment.text, channel.platform).text,
  }));
  return { ...draft, segments };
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
  rules: PostRules,
  channel: NamedChannel,
  post: Post,
  media: MediaById,
  before: { content: Content; reminder: boolean },
) {
  const now = outgoing(rules, post, channel);
  return (
    now.reminder !== before.reminder ||
    !isEqual(contentOf(rules, channel, now, media), before.content)
  );
}

export function deliveryFor(
  rules: PostRules,
  channel: NamedChannel,
  post: Post,
  media: MediaById,
): Publish["deliveries"][number] {
  const { segments } = draftFor(post, channel);
  const sent = outgoing(rules, post, channel);
  return {
    channel: channel.id,
    ...contentOf(rules, channel, sent, media),
    ...(!isEqual(segments, sent.segments) && {
      texts_with_names: segments.map(({ text }) => text),
    }),
    reminder: sent.reminder,
  };
}

export function isBlank(segments: Segment[]) {
  return segments.every(({ text, media_ids }) => !text.trim() && media_ids.length === 0);
}
