import { call } from "../api";

/** Lets an agent write drafts. The server never sends the token itself again. */
export interface Token {
  id: string;
  name: string;
  /** Unix seconds. */
  created_at: number;
  /** Can be some minutes behind. */
  last_used_at: number | null;
}

export async function getTokens(): Promise<Token[]> {
  return (await call("GET", "/api/tokens")) as unknown as Token[];
}

export async function createToken(name: string): Promise<Token & { secret: string }> {
  return (await call("POST", "/api/tokens", { name })) as unknown as Token & { secret: string };
}

export async function revokeToken(id: string) {
  await call("DELETE", `/api/tokens/${id}`);
}
