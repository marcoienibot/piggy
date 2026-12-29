export type SessionState = "setup" | "signed_out" | "signed_in";

/** Piggy answered no. The message is written for the user. */
export class Refused extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}

/** No answer from Piggy itself: offline, a timeout, or a proxy error page. */
export class Unreachable extends Error {
  constructor() {
    super("Cannot reach Piggy. Check your connection and try again.");
  }
}

export async function getSession(): Promise<SessionState> {
  const response = await request("GET", "/api/session");
  const body = await json(response);
  switch (body?.state) {
    case "setup":
    case "signed_out":
    case "signed_in":
      return body.state;
    default:
      throw new Unreachable();
  }
}

export function setUp(code: string, password: string) {
  return write("POST", "/api/setup", { code, password });
}

export function signIn(password: string) {
  return write("POST", "/api/session", { password });
}

export function signOut() {
  return write("DELETE", "/api/session");
}

async function write(method: string, path: string, body?: object) {
  const response = await request(method, path, body);
  if (response.status === 204) {
    return;
  }
  const error = (await json(response))?.error;
  throw typeof error === "string" ? new Refused(error, response.status) : new Unreachable();
}

async function request(method: string, path: string, body?: object) {
  try {
    return await fetch(path, {
      method,
      headers: body && { "Content-Type": "application/json" },
      body: body && JSON.stringify(body),
      cache: "no-store",
      // A phone that left the home network can wait minutes for a connection to fail.
      signal: AbortSignal.timeout(10_000),
    });
  } catch {
    throw new Unreachable();
  }
}

async function json(response: Response): Promise<Record<string, unknown> | null> {
  try {
    return await response.json();
  } catch {
    return null;
  }
}
