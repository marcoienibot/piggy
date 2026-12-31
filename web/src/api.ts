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

/** Signs out all other browsers. */
export function changePassword(current: string, password: string) {
  return write("PUT", "/api/password", { current, new: password });
}

export function signOut() {
  return write("DELETE", "/api/session");
}

async function write(method: string, path: string, body?: object) {
  const response = await request(method, path, { body });
  if (response.status !== 204) {
    throw await refusal(response);
  }
}

/** Returns the JSON of the answer, or `null` if there is nothing to tell. */
export async function call(
  method: string,
  path: string,
  body?: object,
  options: Pick<RequestOptions, "timeout" | "signal"> = {},
) {
  const response = await request(method, path, { body, ...options });
  if (response.status === 204) {
    return null;
  }
  const answer = response.ok && (await json(response));
  if (!answer) {
    throw response.ok ? new Unreachable() : await refusal(response);
  }
  return answer;
}

export interface RequestOptions {
  /** Sent as JSON, except for files. */
  body?: object | Blob;
  timeout?: number;
  signal?: AbortSignal;
  fetch?: typeof fetch;
}

export async function request(method: string, path: string, options: RequestOptions = {}) {
  const { body, signal, timeout = 10_000, fetch = globalThis.fetch } = options;
  const isJson = body && !(body instanceof Blob);
  // A phone that left the home network can wait minutes for a connection to fail.
  const signals = [AbortSignal.timeout(timeout)];
  if (signal) {
    signals.push(signal);
  }
  try {
    return await fetch(path, {
      method,
      headers: isJson ? { "Content-Type": "application/json" } : undefined,
      body: isJson ? toJson(body) : body,
      cache: "no-store",
      signal: AbortSignal.any(signals),
    });
  } catch {
    throw new Unreachable();
  }
}

/**
 * A text that was cut in the middle of an emoji has half of it at its end. The server could not read any of the
 * JSON with that.
 */
function toJson(body: object) {
  return JSON.stringify(body, (_, value) =>
    typeof value === "string" ? value.toWellFormed() : value,
  );
}

/** Reads a stream of events until it ends. Gives up when nothing arrives for `timeout`. */
export async function readEvents(
  method: string,
  path: string,
  { body, signal, timeout, fetch = globalThis.fetch }: RequestOptions & { timeout: number },
  onData: (data: string) => void,
) {
  const silence = new AbortController();
  let timer = setTimeout(() => silence.abort(), timeout);
  try {
    const signals = signal ? [signal, silence.signal] : [silence.signal];
    const response = await fetch(path, {
      method,
      headers: body && { "Content-Type": "application/json" },
      body: body && toJson(body),
      cache: "no-store",
      signal: AbortSignal.any(signals),
    });
    const isStream = response.headers.get("Content-Type")?.startsWith("text/event-stream");
    if (!response.ok || !isStream || !response.body) {
      throw await refusal(response);
    }
    const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
    let unread = "";
    for (;;) {
      const { value, done } = await reader.read();
      if (done) {
        return;
      }
      clearTimeout(timer);
      timer = setTimeout(() => silence.abort(), timeout);
      const lines = (unread + value).split("\n");
      unread = lines.pop() ?? "";
      for (const line of lines) {
        if (line.startsWith("data:")) {
          onData(line.slice("data:".length));
        }
      }
    }
  } catch (error) {
    throw error instanceof Refused ? error : new Unreachable();
  } finally {
    clearTimeout(timer);
  }
}

/** The error to throw for an answer that is not the expected one. */
export async function refusal(response: Response) {
  const error = (await json(response))?.error;
  if (typeof error === "string") {
    return new Refused(error, response.status);
  }
  if (response.status === 413) {
    // Reverse proxies have limits of their own, and answer with a page.
    return new Refused("It is too large for the server or the proxy in front of it.", 413);
  }
  return new Unreachable();
}

export async function json(response: Response): Promise<Record<string, unknown> | null> {
  try {
    return await response.json();
  } catch {
    return null;
  }
}
