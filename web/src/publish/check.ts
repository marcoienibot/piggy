import type { NamedChannel } from "../channels/useChannels";
import { SERVICE_NAMES } from "../channels/useChannels";
import type { Fit } from "../drafts/fit";
import { placeIn } from "../people/names";
import type { PostRules } from "../people/people";
import type { Problem, TextCount } from "../rules/useRules";
import type { Post, Segment } from "../sync/db";
import { checkFor, forRules, type MediaById, type Outgoing, outgoing } from "./content";

/** What the rules find, or what is wrong with the channel itself. */
export type Obstacle = Omit<Problem, "code">;

/** A channel that can still get the post, with what it would get now. */
export interface Target {
  channel: NamedChannel;
  outgoing: Outgoing;
  /** It has a text of its own. */
  isOwn: boolean;
  takesThreads: boolean;
  counts: TextCount[];
  problems: Obstacle[];
}

export function targetFor(
  rules: PostRules,
  channel: NamedChannel,
  post: Post,
  media: MediaById,
): Target {
  const sent = outgoing(rules, post, channel);
  const blank = { id: "", text: "", media_ids: [] };
  const thread = rules.check(forRules(channel, { ...sent, segments: [blank, blank] }, media));
  return {
    channel,
    outgoing: sent,
    isOwn: Boolean(post.variants[channel.id]?.segments),
    takesThreads: !thread.problems.some(({ code }) => code === "replies_unsupported"),
    counts: rules.check(forRules(channel, sent, media)).counts,
    problems: [...problemsWith(channel), ...checkFor(rules, channel, sent, media)],
  };
}

function problemsWith({ state, service, platformName, note }: NamedChannel): Obstacle[] {
  if (state === "ready") {
    return note ? [{ severity: "warning", message: note }] : [];
  }
  const advice = {
    // A direct account always has a note.
    reconnect: `${SERVICE_NAMES[service]} lost the access to this account. Reconnect it there, then refresh the channels in the settings of Piggy.`,
    gone: `${platformName} is not connected any more. Take the channel out of this post, or connect it again in the settings.`,
  };
  return [{ severity: "error", message: note ?? advice[state] }];
}

/** The tightest limit for every post of a thread, among the channels that get this text. */
export function measure(
  rules: PostRules,
  targets: Target[],
  media: MediaById,
  segments: Segment[],
): (Fit | undefined)[] {
  const all = targets.map(({ channel, outgoing, takesThreads }) => {
    const written = segments.map(({ text }) => rules.writeOut(text, channel.platform));
    const sent = segments.map((segment, index) => ({ ...segment, ...written[index] }));
    return {
      name: channel.platformName,
      label: channel.label,
      takesThreads,
      written,
      ...rules.check(forRules(channel, { ...outgoing, segments: sent }, media)),
    };
  });
  return segments.map((_, index) => {
    const tooLong = all.filter(({ problems }) =>
      problems.some(({ code, segment }) => code === "text_too_long" && segment === index),
    );
    const fits = all.flatMap(({ name, counts, written }) => {
      const [count, text] = [counts[index], written[index]];
      if (count?.limit === undefined || !text) {
        return [];
      }
      const { used, limit, overflow_at } = count;
      // The user sees the names, and not what the network gets.
      const overflowAt = overflow_at === undefined ? undefined : placeIn(text, overflow_at);
      return [{ used, limit, name, overflowAt }];
    });
    const [tightest] = fits.sort((a, b) => a.limit - a.used - (b.limit - b.used));
    // Another platform can be stricter with the same text if it counts in another way.
    const share = Math.min(...fits.map(({ used, limit }) => limit / used));
    return (
      tightest && {
        ...tightest,
        share,
        isTooLong: tooLong.length > 0,
        splitIn: tooLong.find(({ takesThreads }) => takesThreads)?.label,
      }
    );
  });
}

/** How many characters are left in the post of the thread that has the least room. */
export function roomLeft({ counts }: Target): number | undefined {
  const room = counts.flatMap(({ used, limit }) => (limit === undefined ? [] : [limit - used]));
  return room.length > 0 ? Math.min(...room) : undefined;
}

/** A problem, for all channels that have it at the same place. */
export interface Finding {
  problem: Obstacle;
  targets: Target[];
  /** The channel to edit to solve it. `null`: the text that they share. */
  tab: string | null;
}

export function findingsOf(targets: Target[]): Finding[] {
  const findings = new Map<string, Finding>();
  for (const target of targets) {
    for (const problem of target.problems) {
      const isShared = !target.isOwn && problem.segment !== undefined && !problem.setting;
      const tab = isShared ? null : target.channel.id;
      const { message, segment, media, setting } = problem;
      const key = JSON.stringify([tab, message, segment, media, setting]);
      const finding = findings.get(key) ?? { problem, targets: [], tab };
      finding.targets.push(target);
      findings.set(key, finding);
    }
  }
  const isWarning = ({ problem }: Finding) => (problem.severity === "warning" ? 1 : 0);
  return [...findings.values()].sort((a, b) => isWarning(a) - isWarning(b));
}
