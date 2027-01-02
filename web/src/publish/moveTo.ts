import { type Channels, channelOf, type NamedChannel } from "../channels/useChannels";
import type { KnownGroup } from "../groups/groups";
import type { Rules } from "../rules/useRules";
import type { Choices, Post } from "../sync/db";
import { isEqual } from "../sync/segments";
import { isReminder } from "./content";
import { initialSettings } from "./settings/fields";
import { isOfAccount } from "./settings/lookups";

export interface Move {
  add: Added[];
  remove: NamedChannel[];
  /** Those of `remove` that nothing in `add` is for. */
  alone: NamedChannel[];
}

/** An account that gets the post instead of others on the same network. */
interface Added {
  channel: NamedChannel;
  /** The one that it has its settings from. */
  from?: NamedChannel;
  choices: Choices;
  /** Whether the user chose something for the others that it does not have. */
  isIncomplete: boolean;
}

/**
 * What changes in a post that goes to the accounts of a group instead. An account gives its place to the one on the same
 * network, unless the group has several. What cannot change any more is `fixed`, and what this browser does not know stays.
 */
export function moveTo(
  group: KnownGroup,
  post: Post,
  channels: Channels,
  isFixed: (channel: string) => boolean,
  rules: Rules,
): Move {
  const remove = post.channels.flatMap((id) => {
    const isStaying = group.channels.includes(id) || isFixed(id);
    return isStaying ? [] : (channels.get(id) ?? []);
  });
  const ready = group.channels
    .map((id) => channelOf(channels, id))
    .filter(({ state }) => state === "ready");
  const add = ready.flatMap((channel): Added[] => {
    const isOnSame = ({ network }: NamedChannel) => network === channel.network;
    const isNew = !post.channels.includes(channel.id) && !isFixed(channel.id);
    const before = isNew && ready.filter(isOnSame).length === 1 ? remove.filter(isOnSame) : [];
    return before.length > 0 ? [takeOver(post, before, channel, rules)] : [];
  });
  const replaced = add.map(({ channel }) => channel.network);
  return { add, remove, alone: remove.filter(({ network }) => !replaced.includes(network)) };
}

/** What the user sees last counts, and not what the channel had in this post before. */
function takeOver(post: Post, before: NamedChannel[], channel: NamedChannel, rules: Rules): Added {
  const choicesOf = ({ id }: NamedChannel) => post.variants[id] ?? { settings: {}, reminder: null };
  const from = before.find(
    ({ service, platform }) => service === channel.service && platform === channel.platform,
  );
  const usual = { settings: initialSettings(rules, channel), reminder: null };
  const own = post.variants[channel.id] ?? usual;
  const isOwn = ([name]: [string, unknown]) => isOfAccount(channel, name);
  const choices = from
    ? {
        settings: Object.fromEntries([
          ...Object.entries(choicesOf(from).settings).filter((entry) => !isOwn(entry)),
          ...Object.entries(own.settings).filter(isOwn),
        ]),
        // Where there is nothing to choose, it only says what that account can do.
        reminder: (from.reminders === "choice" ? choicesOf(from) : own).reminder,
      }
    : own;
  const isIncomplete = before.some((other) => {
    const { settings, reminder } = choicesOf(other);
    const usual = initialSettings(rules, { ...other, defaults: {} });
    const isThere = ([name, value]: [string, unknown]) => {
      const now = choices.settings[name];
      return isOfAccount(other, name) ? now !== undefined : isEqual(value, now ?? usual[name]);
    };
    const isOther =
      other.reminders === "choice" &&
      reminder !== null &&
      reminder !== isReminder(channel, choices.reminder);
    return isOther || !Object.entries(settings).every(isThere);
  });
  return { channel, from, choices, isIncomplete };
}
