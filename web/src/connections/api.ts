import { json, refusal, request, Unreachable } from "../api";
import type { Service } from "../sync/db";

/** What the server tells about Buffer or Postiz. It never sends the key. */
export interface Connection {
  account: string | null;
  url: string | null;
  /** Unix seconds. */
  checked_at: number;
  /** Why the last check failed. */
  error: string | null;
}

export type Connections = Record<Service, Connection | null>;

/** The server asks Buffer or Postiz before it answers. */
const TIMEOUT_MS = 90_000;

export async function getConnections(): Promise<Connections> {
  return (await call("GET", "/api/connections")) as unknown as Connections;
}

export async function connect(
  service: Service,
  secrets: { api_key: string; url?: string },
): Promise<Connection> {
  return (await call("PUT", `/api/connections/${service}`, secrets)) as unknown as Connection;
}

export async function refresh(service: Service): Promise<Connection> {
  return (await call("POST", `/api/connections/${service}/refresh`)) as unknown as Connection;
}

export async function disconnect(service: Service) {
  await call("DELETE", `/api/connections/${service}`);
}

/** What Postiz offers for a setting, such as the boards of an account. */
export async function lookUp(channel: string, tool: string, data: Record<string, string>) {
  return (await call("POST", `/api/channels/${channel}/lookup`, { tool, data }))?.output;
}

/** Asks the services what became of everything that is due. The answer arrives by sync. */
export async function checkDeliveries() {
  await call("POST", "/api/deliveries/check");
}

async function call(method: string, path: string, body?: object) {
  const response = await request(method, path, { body, timeout: TIMEOUT_MS });
  if (response.status === 204) {
    return null;
  }
  const answer = response.ok && (await json(response));
  if (!answer) {
    throw response.ok ? new Unreachable() : await refusal(response);
  }
  return answer;
}
