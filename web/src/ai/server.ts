import { json, readEvents, refusal, request, Unreachable } from "../api";

/** The server sends something every 10 seconds while the AI works. */
const SILENCE_MS = 35_000;

export interface Model {
  /** Like `claude/sonnet`. */
  id: string;
  name: string;
}

export interface Provider {
  name: string;
  is_installed: boolean;
  /** Why it cannot be used, and what to do about it. */
  problem: string | null;
  models: Model[];
}

export interface Status {
  providers: Provider[];
  /** The model that is used if the user did not choose one. */
  automatic: string | null;
}

export async function getStatus(signal: AbortSignal): Promise<Status> {
  // The server first ends the runs that wait already, which take up to 2 minutes each.
  const response = await request("GET", "/api/ai", { signal, timeout: 300_000 });
  const status = response.ok ? await json(response) : null;
  if (!Array.isArray(status?.providers)) {
    throw new Unreachable();
  }
  return status as unknown as Status;
}

export interface EditRequest {
  instruction: string;
  post: string;
  max_characters?: number;
  /** Empty for the one that fits best. */
  model: string;
}

type Progress =
  | { state: "queued" | "running" }
  | { state: "done"; text: string }
  | { state: "failed"; problem: string };

/** Returns the text after the edit. Throws an `Error` that is written for the user. */
export async function edit(
  body: EditRequest,
  onProgress: (state: "queued" | "running") => void,
  signal: AbortSignal,
): Promise<string> {
  let last: Progress | undefined;
  await readEvents("POST", "/api/ai/edit", { body, signal, timeout: SILENCE_MS }, (data) => {
    last = JSON.parse(data) as Progress;
    if (last.state === "queued" || last.state === "running") {
      onProgress(last.state);
    }
  });
  // TypeScript does not see that the function above ran.
  const end = last as Progress | undefined;
  switch (end?.state) {
    case "done":
      return end.text;
    case "failed":
      throw new Error(end.problem);
    default:
      throw new Unreachable();
  }
}

/** The alt text arrives like every other change. */
export async function writeAltText(media: string) {
  const response = await request("POST", "/api/ai/alt-text", { body: { media } });
  if (response.status !== 204) {
    throw await refusal(response);
  }
}
