import * as api from "../api";
import type { Service as Publisher } from "../sync/db";

/** What the user connects with a key. */
export type Service = Exclude<Publisher, "direct">;

/** What the server tells about Buffer or Postiz. It never sends the key. */
export interface Connection {
  account: string | null;
  url: string | null;
  /** Unix seconds. */
  checked_at: number;
  /** Why the last check failed. */
  error: string | null;
  /** How many there are to publish to. Sync brings them, and can be later. */
  channels: number;
}

export type Connections = Record<Service, Connection | null>;

/**
 * An account that Piggy publishes to by itself. The server never sends a secret. Everything else that the user entered is
 * here, too, by the name of its field in the form.
 */
export interface Account {
  /** Its name is there, too. */
  channel: string;
  /** Such as "mastodon". */
  network: string;
  /** An address, if the user has to know the server. */
  server?: string;
  /** The user name on Bluesky. */
  handle?: string;
  /** The id of a channel or group on Telegram. */
  chat?: string;
  /** To a channel on Discord. */
  link?: string;
  /** The user name of the bot on Telegram. */
  bot?: string;
  /** Of a site with WordPress. */
  username?: string;
  /** Unix seconds. */
  checked_at: number;
  /** Why the last check failed. */
  error: string | null;
}

/** The server asks the service or the network before it answers. */
const TIMEOUT_MS = 90_000;

export async function getConnections(): Promise<Connections> {
  return (await call("GET", "/api/connections")) as unknown as Connections;
}

export async function connect(
  service: Service,
  login: Record<string, string>,
  signal: AbortSignal,
): Promise<Connection> {
  const path = `/api/connections/${service}`;
  return (await call("PUT", path, login, signal)) as unknown as Connection;
}

export async function refresh(service: Service): Promise<Connection> {
  return (await call("POST", `/api/connections/${service}/refresh`)) as unknown as Connection;
}

export async function disconnect(service: Service) {
  await call("DELETE", `/api/connections/${service}`);
}

export async function getAccounts(): Promise<Account[]> {
  return (await call("GET", "/api/accounts")) as unknown as Account[];
}

/** An account that is there already gets the new login. `login` has what the network needs. */
export async function connectAccount(
  network: string,
  login: Record<string, string>,
  signal: AbortSignal,
): Promise<Account> {
  const form = { network, ...login };
  return (await call("POST", "/api/accounts", form, signal)) as unknown as Account;
}

/** Refused if the login is for another account. */
export async function replaceLogin(
  { channel, network }: Account,
  login: Record<string, string>,
  signal: AbortSignal,
): Promise<Account> {
  const form = { network, ...login };
  return (await call("PUT", `/api/accounts/${channel}`, form, signal)) as unknown as Account;
}

/** A channel or group on Telegram. */
export interface Chat {
  /** What the form takes. */
  chat: string;
  name: string;
  handle: string | null;
  is_channel: boolean;
}

/** Where a bot was added, or where something happened that it got to know, during the last 24 hours. */
export async function findChats(token: string): Promise<{ chats: Chat[]; is_all: boolean }> {
  const answer = await call("POST", "/api/accounts/telegram/chats", { token });
  return answer as unknown as { chats: Chat[]; is_all: boolean };
}

/** A channel on Discord. */
export interface DiscordChannel {
  /** What the form takes. */
  link: string;
  /** Such as "#news". */
  name: string;
  server: string;
}

export interface DiscordChannels {
  channels: DiscordChannel[];
  is_all: boolean;
  /** Where the user can add the bot to a server. */
  invitation: string;
}

/** The channels that a bot can see. */
export async function findDiscordChannels(token: string): Promise<DiscordChannels> {
  const answer = await call("POST", "/api/accounts/discord/channels", { token });
  return answer as unknown as DiscordChannels;
}

export async function refreshAccount(channel: string): Promise<Account> {
  return (await call("POST", `/api/accounts/${channel}/refresh`)) as unknown as Account;
}

export async function disconnectAccount(channel: string) {
  await call("DELETE", `/api/accounts/${channel}`);
}

/** Adds a channel on which the user publishes by hand, and returns its id. */
export async function addManual(network: string, name: string, signal: AbortSignal) {
  const answer = await call("POST", "/api/channels", { network, name }, signal);
  return (answer as { channel: string }).channel;
}

export async function removeManual(channel: string) {
  await call("DELETE", `/api/channels/${channel}`);
}

/** What Postiz or the network offers for a setting, such as the boards of an account. */
export async function lookUp(channel: string, tool: string, data: Record<string, string>) {
  return (await call("POST", `/api/channels/${channel}/lookup`, { tool, data }))?.output;
}

/** Asks what became of everything that is due. The answer arrives by sync. */
export async function checkDeliveries() {
  await call("POST", "/api/deliveries/check");
}

const call = (method: string, path: string, body?: object, signal?: AbortSignal) =>
  api.call(method, path, body, { timeout: TIMEOUT_MS, signal });
