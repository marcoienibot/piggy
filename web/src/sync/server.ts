import { json, type RequestOptions, readEvents, refusal, request, Unreachable } from "../api";
import type { Mutation, WireRow } from "./db";
import type { PullAnswer, PushAnswer } from "./outbox";

/** The server sends something every 30 seconds, so after this long the connection must be dead. */
const SILENCE_MS = 75_000;

/** The sync part of the HTTP interface. See docs/SYNC.md. */
export class Server {
  constructor(private readonly fetch: typeof globalThis.fetch) {}

  async push(mutations: Mutation[], signal: AbortSignal): Promise<PushAnswer> {
    const answer = await this.#json("POST", "/api/sync/push", {
      // Tells the server how old a change is, even if the clock of this device is wrong.
      body: { mutations, now: Date.now() },
      signal,
      timeout: 30_000,
    });
    const { results, rows } = answer as unknown as PushAnswer;
    const answered = new Set(Array.isArray(results) ? results.map(({ id }) => id) : []);
    if (!Array.isArray(rows) || !mutations.every(({ id }) => answered.has(id))) {
      throw new Unreachable();
    }
    return { results, rows };
  }

  async pull(since: number, idle: boolean, signal: AbortSignal): Promise<PullAnswer> {
    const path = `/api/sync/pull?since=${since}&idle=${idle}`;
    const answer = await this.#json("GET", path, { signal, timeout: 30_000 });
    const { rows, seq } = answer as unknown as PullAnswer;
    if (!Array.isArray(rows) || typeof seq !== "number") {
      throw new Unreachable();
    }
    return { rows, seq };
  }

  async upload(
    id: string,
    blob: Blob,
    describe: boolean,
    signal: AbortSignal,
  ): Promise<WireRow<"media">> {
    // A connection slower than 20 kB/s is as good as dead.
    const timeout = 60_000 + Math.ceil(blob.size / 20);
    const path = `/api/media/${id}${describe ? "" : "?describe=false"}`;
    const answer = await this.#json("PUT", path, { body: blob, signal, timeout });
    const row = answer as unknown as WireRow<"media">;
    if (row.id !== id || !row.data) {
      throw new Unreachable();
    }
    return row;
  }

  /** Calls `onSeq` with the latest seq, now and after every change, until the connection ends. */
  async listen(onSeq: (seq: number) => void, signal: AbortSignal) {
    const options = { signal, timeout: SILENCE_MS, fetch: this.fetch };
    await readEvents("GET", "/api/sync/events", options, (data) => onSeq(Number(data)));
  }

  async #json(method: string, path: string, options: RequestOptions) {
    const response = await request(method, path, { ...options, fetch: this.fetch });
    const body = response.ok && (await json(response));
    if (!body) {
      throw await refusal(response);
    }
    return body;
  }
}
