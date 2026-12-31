import { useLiveQuery } from "dexie-react-hooks";
import { useMemo } from "react";
import { type Rules, useRules } from "../rules/useRules";
import { type Channel, db, type Row, rowsOf, view } from "../sync/db";

/** A channel with the names that the user knows it by. */
export interface NamedChannel extends Channel {
  id: string;
  /** Such as "X". */
  platformName: string;
  /** Such as "Acme", with as much of ", @acme, via Buffer" as it takes to tell it from the others. */
  account: string;
  /** For sentences and lists, such as "X (Acme)". */
  label: string;
}

export type Channels = Map<string, NamedChannel>;

/** All channels by id, in the order in which lists show them. Undefined while loading. */
export function useChannels(): Channels | undefined {
  const { rules } = useRules();
  const rows = useLiveQuery(() => rowsOf(db, "channel").toArray()) as Row<"channel">[] | undefined;
  return useMemo(() => {
    const channels = rows?.flatMap((row) => {
      const channel = view(row);
      return channel ? [named(row.id, channel, rules)] : [];
    });
    return channels && new Map(distinct(channels).map((channel) => [channel.id, channel]));
  }, [rows, rules]);
}

/**
 * Changes when an account is connected, stops working, gets another name or is removed, also on another device. Sync
 * brings only the channels of it.
 */
export function useChannelStates(): string | undefined {
  const channels = useChannels();
  const states = channels && [...channels.values()];
  return states
    ?.map(({ id, state, name, handle }) => [id, state, name, handle].join(" "))
    .sort()
    .join();
}

export function named(id: string, channel: Channel, rules?: Rules): NamedChannel {
  const known = rules?.find(channel.service, channel.platform)?.platform.name;
  const platformName = known ?? channel.platform.replace(/^./, (first) => first.toUpperCase());
  return withAccount({ ...channel, id, platformName }, channel.name);
}

function withAccount(channel: Omit<NamedChannel, "account" | "label">, account: string) {
  return { ...channel, account, label: `${channel.platformName} (${account})` };
}

/** Two accounts can have the same name, and the same account can be in Buffer, in Postiz and in Piggy. */
function distinct(channels: NamedChannel[]): NamedChannel[] {
  return channels
    .map((channel) => {
      const { id, label, name, handle, service } = channel;
      const twins = channels.filter((other) => other.id !== id && other.label === label);
      const isInSameService = (other: NamedChannel) => other.service === service;
      const details = [
        twins.some(isInSameService) && handle && `@${handle}`,
        !twins.every(isInSameService) && `via ${SERVICE_NAMES[service]}`,
      ];
      return withAccount(channel, [name, ...details].filter(Boolean).join(", "));
    })
    .sort((a, b) => a.label.localeCompare(b.label));
}

/** A post can name a channel that this browser does not know, for example after a backup was restored. */
export function channelOf(channels: Channels, id: string): NamedChannel {
  return channels.get(id) ?? { ...UNKNOWN, id };
}

const UNKNOWN: Omit<NamedChannel, "id"> = {
  service: "buffer",
  platform: "",
  name: "",
  platformName: "Unknown channel",
  account: "",
  label: "a channel that Piggy does not know any more",
  handle: null,
  kind: null,
  state: "gone",
  note: null,
  text_limit: null,
  reminders: "never",
  default_reminder: false,
  slots: null,
  boards: null,
  schema: null,
  tools: [],
  defaults: {},
};

export const SERVICE_NAMES = { buffer: "Buffer", postiz: "Postiz", direct: "Piggy" };

/** Names that the services have for the same platform. */
const SAME_PLATFORM: Record<string, string> = {
  twitter: "x",
  googlebusiness: "gmb",
  "linkedin-page": "linkedin",
  "instagram-standalone": "instagram",
};

/** The groups of channels that seem to publish to the same account in different ways. */
export function sameAccounts(channels: NamedChannel[]): NamedChannel[][] {
  const accounts = [...new Set(channels.map(accountOf))];
  return (
    accounts
      // Not every service says on which server of Mastodon an account is. Then it can be any one with that name.
      .filter((account) => !accounts.some((other) => other.startsWith(`${account}@`)))
      .map((account) =>
        channels.filter((channel) => `${account}@`.startsWith(`${accountOf(channel)}@`)),
      )
      .filter((group) => new Set(group.map(({ service }) => service)).size > 1)
  );
}

function accountOf({ platform, handle, name }: NamedChannel) {
  const account = (handle ?? name).replace(/^@/, "").toLowerCase();
  return `${SAME_PLATFORM[platform] ?? platform}/${account}`;
}

/** Such as "Bluesky in Buffer and Bluesky in Postiz seem to be the same account." Each sentence is there once. */
export function describeSame(groups: NamedChannel[][]): string[] {
  const sentences = groups.map((group) => {
    const names = group.map(
      ({ platformName, service }) => `${platformName} in ${SERVICE_NAMES[service]}`,
    );
    return `${listed(names.sort())} seem to be the same account.`;
  });
  return [...new Set(sentences)];
}

/** "X", "X and LinkedIn" or "X, LinkedIn and Threads". */
export function listed(names: string[]) {
  return names.length < 2 ? names.join() : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}
