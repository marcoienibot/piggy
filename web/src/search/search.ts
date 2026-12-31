import type { Channels, NamedChannel } from "../channels/useChannels";
import { isLive, needsAttention } from "../publish/progress";
import type { PostWithProgress } from "../publish/usePublishing";
import { mediaOf, segmentsOf } from "../sync/segments";

/** The parts that all have to be there. A script without spaces is found by any part of a text. */
export function wordsOf(search: string) {
  return folded(search)
    .split(/\s+/)
    .filter((word) => word !== "");
}

/** Everything that a post is found by. A word has no line break, so it is never found across two texts. */
export function textOf(
  { post, progress }: PostWithProgress,
  channels: Channels,
  altTexts: Map<string, string | undefined>,
) {
  const segments = segmentsOf(post);
  // What went out can be different from the post by now. What did not is of no use once the user is done with it.
  const deliveries = progress.filter((one) => isLive(one) || needsAttention(one, post));
  const contents = deliveries.map(({ content }) => content);
  const sent = contents.flatMap(({ segments }) => segments);
  const settings = [...Object.values(post.variants), ...contents].map(({ settings }) => settings);
  const isOut = progress.some(isLive);
  const ids = isOut ? progress.map(({ channel }) => channel) : post.channels;
  const texts = [
    ...segments.map(({ text }) => text),
    ...post.copies.map(({ text }) => text),
    ...mediaOf(segments).map((id) => altTexts.get(id)),
    ...sent.flatMap(({ text, media }) => [text, ...media.map(({ alt_text }) => alt_text)]),
    ...deliveries.flatMap(({ texts_with_names }) => texts_with_names ?? []),
    ...settings.flatMap(titlesIn),
    ...ids.flatMap((id) => namesOf(channels.get(id))),
  ];
  return folded([...new Set(texts)].join("\n"));
}

/** Without what people leave out when they search: case, accents, apostrophes, and letters that only look special. */
function folded(text: string) {
  // Only the accents of Latin, Greek and Cyrillic. In other scripts, such marks can be vowels.
  const plain = text.normalize("NFKD").replace(/[\u0300-\u036f'‘’]/g, "");
  // In lower case, "ß" and "ss" would be different, and so would the two forms of the Greek "σ". There is also an "ẞ",
  // which only becomes "SS" by way of "ß".
  return plain.toLowerCase().toUpperCase();
}

function namesOf(channel?: NamedChannel) {
  const { platformName, platform, name, handle } = channel ?? {};
  return [platformName, platform, name, handle && `@${handle}`];
}

/** Each community on Reddit has one of its own, for example. */
function titlesIn(settings: unknown): string[] {
  if (typeof settings !== "object" || settings === null) {
    return [];
  }
  return Object.entries(settings).flatMap(([key, value]) =>
    key === "title" && typeof value === "string" ? [value] : titlesIn(value),
  );
}
