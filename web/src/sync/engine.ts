import { liveQuery } from "dexie";
import { Refused } from "../api";
import type { Db, Waiting } from "./db";
import {
  finishPull,
  finishPush,
  finishUpload,
  getPosition,
  isNeeded,
  nextUpload,
  type PushAnswer,
  refuseUpload,
  takeBatch,
} from "./outbox";
import { Server } from "./server";

const MAX_BATCH = 100;
const FIRST_PAUSE_MS = 5_000;
const LONGEST_PAUSE_MS = 60_000;

/** The server understood the request and will never accept it, so sending it again is no use. */
const FINAL = [400, 413, 415, 422];

interface Options {
  db: Db;
  fetch: typeof fetch;
  /** The server did not answer, or did not accept the session. Or it answers again after that. */
  onTrouble: () => void;
  /** Collects the changes of this many milliseconds before sending them. */
  delay?: number;
}

/** Moves changes between IndexedDB and the server. One tab at a time runs it. */
export class Engine {
  readonly #db: Db;
  readonly #server: Server;
  readonly #onTrouble: () => void;
  readonly #delay: number;

  readonly #exchangeBell = new Bell();
  readonly #uploadBell = new Bell();
  readonly #listenBell = new Bell();

  /** Whether the server may have changes that are not stored here. */
  #behind = true;
  /** Whether the server may have lost changes since the last pull. An upload could hide that. */
  #unchecked = true;
  #cursor = -1;
  #upload: { id: string; abort: AbortController } | undefined;
  #connection = new AbortController();

  constructor({ db, fetch, onTrouble, delay = 1_000 }: Options) {
    this.#db = db;
    this.#server = new Server(fetch);
    this.#onTrouble = onTrouble;
    this.#delay = delay;
  }

  async run(signal: AbortSignal) {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const outbox = liveQuery(() => this.#db.outbox.orderBy("n").toArray()).subscribe({
      next: (waiting) => {
        if (this.#upload && !isNeeded(waiting, this.#upload.id)) {
          this.#upload.abort.abort();
        }
        if (waiting.some(isUpload)) {
          this.#uploadBell.ring();
        }
        if (!waiting.every(isUpload)) {
          timer ??= setTimeout(() => {
            timer = undefined;
            this.#exchangeBell.ring();
          }, this.#delay);
        }
      },
      error: console.error,
    });
    try {
      await Promise.all([
        this.#repeat("exchange", () => this.#exchange(signal), this.#exchangeBell, signal),
        this.#repeat("upload", () => this.#uploadAll(signal), this.#uploadBell, signal),
        this.#listen(signal),
      ]);
    } finally {
      outbox.unsubscribe();
      clearTimeout(timer);
    }
  }

  /** Tries everything again now, on a new connection: the old one may be dead without a sign. */
  reconnect() {
    this.#checkAgain();
    this.#connection.abort();
    for (const bell of [this.#exchangeBell, this.#uploadBell, this.#listenBell]) {
      bell.ring({ endPause: true });
    }
  }

  #checkAgain() {
    this.#behind = true;
    this.#unchecked = true;
  }

  /** Sends what is waiting without collecting more of it first. */
  flush() {
    this.#exchangeBell.ring({ endPause: true });
  }

  /** Runs `step` every time the bell rings, and slower and slower while it fails. */
  async #repeat(name: string, step: () => Promise<void>, bell: Bell, signal: AbortSignal) {
    const key = `trouble:${name}`;
    let pause = 0;
    while (!signal.aborted) {
      try {
        await step();
        await this.#db.meta.delete(key);
        if (pause > 0) {
          pause = 0;
          this.#onTrouble();
        }
      } catch (error) {
        if (signal.aborted) {
          return;
        }
        pause = nextPause(pause);
        const value = error instanceof Error ? error.message : String(error);
        await this.#db.meta.put({ key, value }).catch(console.error);
        this.#onTrouble();
      }
      await bell.wait(signal, pause);
    }
  }

  async #exchange(signal: AbortSignal) {
    try {
      // First, because it shows whether the server lost changes that the waiting ones build on.
      await this.#pull(signal);
      await this.#push(signal);
      await this.#pull(signal);
    } catch (error) {
      this.#checkAgain();
      throw error;
    }
  }

  async #push(signal: AbortSignal) {
    let maxCount = MAX_BATCH;
    for (;;) {
      const batch = await takeBatch(this.#db, maxCount);
      const [first] = batch;
      if (!first) {
        break;
      }
      let answer: PushAnswer;
      try {
        answer = await this.#server.push(batch, signal);
      } catch (error) {
        if (!isFinal(error)) {
          throw error;
        }
        if (batch.length > 1) {
          // One of them must be the reason. One by one, the others get through.
          maxCount = 1;
          continue;
        }
        answer = { results: [{ id: first.id, error: error.message }], rows: [] };
      }
      signal.throwIfAborted();
      await finishPush(this.#db, answer);
      this.#behind = true;
    }
  }

  async #pull(signal: AbortSignal) {
    while (this.#behind) {
      this.#behind = false;
      const { since, idle, seen } = await getPosition(this.#db);
      const answer = await this.#server.pull(since, idle, signal);
      signal.throwIfAborted();
      this.#cursor = answer.seq;
      const hasMore = await finishPull(this.#db, { since, seen }, answer);
      // An event may have set it in the meantime.
      this.#behind ||= hasMore;
    }
    if (this.#unchecked) {
      this.#unchecked = false;
      this.#uploadBell.ring();
    }
  }

  async #uploadAll(signal: AbortSignal) {
    const failed = new Set<string>();
    let trouble: unknown;
    while (!this.#unchecked) {
      const next = await nextUpload(this.#db, failed);
      if (!next) {
        break;
      }
      const abort = new AbortController();
      this.#upload = { id: next.id, abort };
      try {
        if (!next.blob) {
          throw new Refused("The browser no longer has the file.", 400);
        }
        const row = await this.#server.upload(
          next.id,
          next.blob,
          next.describe,
          AbortSignal.any([signal, abort.signal]),
        );
        signal.throwIfAborted();
        await finishUpload(this.#db, row);
      } catch (error) {
        if (isFinal(error)) {
          await refuseUpload(this.#db, next.id, error.message);
        } else if (signal.aborted) {
          throw error;
        } else if (!abort.signal.aborted) {
          // The others may get through. A large file can fail again and again.
          failed.add(next.id);
          trouble ??= error;
        }
      } finally {
        this.#upload = undefined;
      }
    }
    if (trouble) {
      throw trouble;
    }
  }

  async #listen(signal: AbortSignal) {
    let pause = 0;
    while (!signal.aborted) {
      const connection = new AbortController();
      this.#connection = connection;
      const onSeq = (seq: number) => {
        if (pause > 0) {
          pause = 0;
          this.#onTrouble();
        }
        if (seq !== this.#cursor) {
          this.#behind = true;
          this.#exchangeBell.ring();
        }
      };
      await this.#server
        .listen(onSeq, AbortSignal.any([signal, connection.signal]))
        // Whatever the reason, the session check that follows finds out what to tell the user.
        .catch(() => {});
      this.#checkAgain();
      this.#exchangeBell.ring();
      if (!signal.aborted && !connection.signal.aborted) {
        this.#onTrouble();
        pause = nextPause(pause);
        await this.#listenBell.wait(signal, pause);
      }
    }
  }
}

/** What a loop waits for. A ring while nobody waits is remembered. */
class Bell {
  #rung = false;
  #endPause = false;
  #paused = false;
  #wake = () => {};

  ring({ endPause = false } = {}) {
    this.#rung = true;
    this.#endPause ||= endPause;
    if (endPause || !this.#paused) {
      this.#wake();
    }
  }

  /** Waits for a ring. With a `pause`, waits that long, and only a ring with `endPause` ends it. */
  async wait(signal: AbortSignal, pause: number) {
    if (!signal.aborted && !this.#endPause && (pause > 0 || !this.#rung)) {
      this.#paused = pause > 0;
      let timer: ReturnType<typeof setTimeout> | undefined;
      await new Promise<void>((resolve) => {
        this.#wake = resolve;
        signal.addEventListener("abort", this.#wake);
        if (pause > 0) {
          timer = setTimeout(resolve, pause);
        }
      });
      clearTimeout(timer);
      signal.removeEventListener("abort", this.#wake);
      this.#wake = () => {};
      this.#paused = false;
    }
    this.#rung = false;
    this.#endPause = false;
  }
}

function nextPause(pause: number) {
  return Math.min(Math.max(pause * 2, FIRST_PAUSE_MS), LONGEST_PAUSE_MS);
}

function isUpload({ change }: Waiting) {
  return change.type === "upload";
}

function isFinal(error: unknown): error is Refused {
  return error instanceof Refused && FINAL.includes(error.status);
}
