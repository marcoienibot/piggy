import { useLiveQuery } from "dexie-react-hooks";
import { useMemo } from "react";
import { type Rules, useRules } from "../rules/useRules";
import { type Channel, db, type Row, rowsOf, view } from "../sync/db";
import { isManual } from "./manual";

/** A channel with the names that the user knows it by. */
export interface NamedChannel extends Channel {
  id: string;
  /** Its id, which is the same for every service. */
  network: string;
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
  const network = rules?.network(channel.platform).id ?? channel.platform;
  return withAccount({ ...channel, id, network, platformName }, channel.name);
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
        !twins.every(isInSameService) && wayOf(channel),
      ];
      return withAccount(channel, [name, ...details].filter(Boolean).join(", "));
    })
    .sort((a, b) => a.label.localeCompare(b.label));
}

/** One that is gone was removed. */
export function connected(channels: Channels) {
  return [...channels.values()].filter(({ state }) => state !== "gone");
}

/** Whether there is any to choose. */
export function hasAccount(channels: Channels) {
  return connected(channels).length > 0;
}

/** A post can name a channel that this browser does not know, for example after a backup was restored. */
export function channelOf(channels: Channels, id: string): NamedChannel {
  return channels.get(id) ?? { ...UNKNOWN, id };
}

const UNKNOWN: Omit<NamedChannel, "id"> = {
  service: "buffer",
  platform: "",
  network: "",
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

/** How a post gets there. */
export function wayOf(channel: NamedChannel) {
  return isManual(channel) ? "by hand" : `via ${SERVICE_NAMES[channel.service]}`;
}

/** The groups of channels that seem to publish to the same account in different ways. */
export function sameAccounts(channels: NamedChannel[], rules?: Rules): NamedChannel[][] {
  const groups = rules?.sameAccounts(channels) ?? [];
  return groups.map((group) => group.flatMap((index) => channels[index] ?? []));
}

/** Such as "Bluesky in Buffer and Bluesky in Postiz seem to be the same account." Each sentence is there once. */
export function describeSame(groups: NamedChannel[][]): string[] {
  const sentences = groups.map((group) => {
    const names = group.map((channel) => {
      const { platformName, service } = channel;
      return `${platformName} ${isManual(channel) ? "by hand" : `in ${SERVICE_NAMES[service]}`}`;
    });
    return `${listed(names.sort())} seem to be the same account.`;
  });
  return [...new Set(sentences)];
}

/** With the account only if there are several on the same network. */
export function nameAmong(channels: NamedChannel[], { platformName, label }: NamedChannel) {
  const isOnly = channels.filter((other) => other.platformName === platformName).length === 1;
  return isOnly ? platformName : label;
}

/** "X", "X and LinkedIn" or "X, LinkedIn and Threads". */
export function listed(names: string[]) {
  return names.length < 2 ? names.join() : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;
}
