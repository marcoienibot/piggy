import { type ChildProcess, execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rename, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { vi } from "vitest";
import { named } from "../src/channels/useChannels";
import { Db, getRow, type Row, rowsOf, type Segment, view } from "../src/sync/db";
import { Engine } from "../src/sync/engine";
import { newId } from "../src/sync/ids";
import { deletePost, savePost } from "../src/sync/mutations";

const PASSWORD = "correct horse battery";

/** The real server, with an empty data directory of its own. */
export class TestServer {
  #process: ChildProcess | undefined;
  #dataDir = "";
  #port = "0";
  #env: Record<string, string> = {};
  origin = "";

  /** `env` has the options that only a test needs. */
  static async start(env: Record<string, string> = {}) {
    const server = new TestServer();
    server.#env = env;
    server.#dataDir = await mkdtemp(join(tmpdir(), "piggy-e2e-"));
    const setupCode = await server.run({ isNew: true });
    const response = await fetch(`${server.origin}/api/setup`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Origin: server.origin },
      body: JSON.stringify({ code: setupCode, password: PASSWORD }),
    });
    if (!response.ok) {
      throw new Error(await response.text());
    }
    return server;
  }

  /** A process on this port with the data of this server. */
  #spawn(port: string, stderr: "pipe" | "inherit") {
    const program = process.env.PIGGY_BIN ?? "../target/debug/piggy";
    const args = ["--listen", `127.0.0.1:${port}`, "--data-dir", join(this.#dataDir, "data")];
    // Missing, unless a test creates them. The tests must never start the real programs.
    args.push("--claude-path", this.#program("claude"), "--codex-path", this.#program("codex"));
    return spawn(program, args, {
      stdio: ["ignore", "pipe", stderr],
      env: { ...process.env, ...this.#env },
    });
  }

  /** What another Piggy says that somebody starts by mistake with the same data. */
  async startAnother() {
    const another = this.#spawn("0", "pipe");
    let output = "";
    another.stderr?.on("data", (chunk) => {
      output += chunk;
    });
    const timer = setTimeout(() => another.kill(), 10_000);
    const [code] = await once(another, "close");
    clearTimeout(timer);
    return { code, output };
  }

  /** Starts the process. A new one also prints a setup code. */
  async run({ isNew = false } = {}) {
    this.#process = this.#spawn(this.#port, "inherit");
    let output = "";
    let setupCode: string | undefined;
    this.#process.stdout?.on("data", (chunk) => {
      output += chunk;
    });
    await vi.waitFor(() => {
      const [, origin, port] = /open (http:\/\/localhost:(\d+))/i.exec(output) ?? [];
      setupCode = /setup code: (\S+)\n/.exec(output)?.[1];
      if (!origin || !port || (isNew && !setupCode)) {
        throw new Error(`The server did not start. ${output}`);
      }
      this.origin = origin;
      this.#port = port;
    }, 10_000);
    return setupCode;
  }

  /** With "SIGKILL" it gets no chance to finish anything. */
  async kill(signal?: NodeJS.Signals) {
    if (this.#process?.exitCode === null && this.#process.signalCode === null) {
      this.#process.kill(signal);
      await once(this.#process, "exit");
    }
  }

  #program(name: string) {
    return join(this.#dataDir, name);
  }

  /** Installs a shell script in the place of an AI program. */
  async install(name: string, script: string) {
    await writeFile(this.#program(`${name}.sh`), script);
    await symlink(resolve("../crates/server/src/tests/program.sh"), this.#program(name));
  }

  /** What such a script left in a file. */
  left(name: string) {
    return readFile(this.#program(name), "utf8");
  }

  /** The memory that the process uses now, in MB. */
  memory() {
    return Number(execFileSync("ps", ["-o", "rss=", "-p", String(this.#process?.pid)])) / 1024;
  }

  /** Runs SQL while the server is running. */
  sql(sql: string) {
    const database = new DatabaseSync(join(this.#dataDir, "data", "piggy.db"), {
      timeout: 5_000,
    });
    database.exec(sql);
    database.close();
  }

  /** Copies the database. `restoreBackup` puts the copy in its place. */
  backUp() {
    this.sql(`VACUUM INTO '${join(this.#dataDir, "backup.db")}'`);
  }

  async restoreBackup() {
    await this.kill();
    const database = join(this.#dataDir, "data", "piggy.db");
    await rm(`${database}-wal`, { force: true });
    await rm(`${database}-shm`, { force: true });
    await rename(join(this.#dataDir, "backup.db"), database);
    await this.run();
  }

  async stop() {
    await this.kill();
    await rm(this.#dataDir, { recursive: true });
  }

  async signIn() {
    const response = await fetch(`${this.origin}/api/session`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Origin: this.origin },
      body: JSON.stringify({ password: PASSWORD }),
    });
    const cookie = response.headers.get("Set-Cookie")?.split(";")[0];
    if (!cookie) {
      throw new Error(await response.text());
    }
    return cookie;
  }
}

/** One browser: the real sync code, with its own storage and session. */
export class Device {
  readonly #server: TestServer;
  readonly #name: string;
  readonly db: Db;
  readonly troubles = vi.fn();
  readonly requests: string[] = [];
  cookie = "";
  #network = new AbortController();
  /** Lets a request reach the server, then acts as if the connection broke before the answer. */
  loseAnswer: (path: string) => boolean = () => false;
  #stop = new AbortController();
  engine: Engine | undefined;

  constructor(server: TestServer, name: string = newId()) {
    this.#server = server;
    this.#name = name;
    this.db = new Db(name, () => {});
  }

  static async signedIn(server: TestServer) {
    const device = new Device(server);
    device.cookie = await server.signIn();
    device.start();
    return device;
  }

  /** A second tab of the same browser. */
  openTab() {
    const tab = new Device(this.#server, this.#name);
    tab.cookie = this.cookie;
    return tab;
  }

  fetch = async (path: RequestInfo | URL, init: RequestInit = {}): Promise<Response> => {
    const signals = [this.#network.signal];
    if (init.signal) {
      signals.push(init.signal);
    }
    const signal = AbortSignal.any(signals);
    signal.throwIfAborted();
    this.requests.push(`${init.method ?? "GET"} ${path}`);
    const headers = new Headers(init.headers);
    headers.set("Origin", this.#server.origin);
    headers.set("Cookie", this.cookie);
    const response = await fetch(this.#server.origin + path, { ...init, headers, signal });
    if (this.loseAnswer(String(path))) {
      await response.arrayBuffer();
      throw new TypeError("Failed to fetch");
    }
    return response;
  };

  start() {
    this.#stop = new AbortController();
    this.run(this.#stop.signal);
  }

  run(signal: AbortSignal) {
    this.engine = new Engine({
      db: this.db,
      fetch: this.fetch,
      onTrouble: this.troubles,
      delay: 10,
    });
    return this.engine.run(signal);
  }

  stop() {
    this.#stop.abort();
  }

  goOffline() {
    this.#network.abort();
  }

  goOnline() {
    this.#network = new AbortController();
    this.engine?.reconnect();
  }

  async post(id: string) {
    return view(await getRow(this.db, "post", id));
  }

  async texts(id: string) {
    return (await this.post(id))?.segments.map(({ text }) => text);
  }

  /** Changes the text of a post the way the editor does. */
  async write(id: string, ...texts: string[]) {
    const from = (await this.post(id))?.segments ?? [];
    const to = texts.map(
      (text, index): Segment => ({ id: newId(), media_ids: [], ...from[index], text }),
    );
    await savePost(this.db, id, from, to);
  }

  async delete(id: string) {
    const post = await this.post(id);
    if (post) {
      await deletePost(this.db, id, post);
    }
  }

  /** Asks the server for something that does not sync, such as a new connection. */
  async call(method: string, path: string, body?: object) {
    const response = await this.fetch(path, {
      method,
      headers: body && { "Content-Type": "application/json" },
      body: body && JSON.stringify(body),
    });
    const text = await response.text();
    if (!response.ok) {
      throw new Error(text);
    }
    return text ? JSON.parse(text) : null;
  }

  async channels() {
    const rows = (await rowsOf(this.db, "channel").toArray()) as Row<"channel">[];
    return rows.flatMap((row) => {
      const channel = view(row);
      return channel ? [named(row.id, channel)] : [];
    });
  }

  /** What became of a post on every channel. */
  async deliveries(post: string) {
    const rows = (await rowsOf(this.db, "delivery").toArray()) as Row<"delivery">[];
    const deliveries = rows.map(view).filter((delivery) => delivery !== null);
    return deliveries.filter((delivery) => delivery.post === post);
  }

  async waiting() {
    return this.db.outbox.count();
  }

  /** Waits until the server has everything. */
  async sent() {
    await vi.waitFor(async () => {
      if ((await this.waiting()) > 0) {
        throw new Error("Some changes are still waiting.");
      }
    }, 5_000);
  }
}

export function expectSoon(check: () => Promise<void> | void) {
  return vi.waitFor(check, 5_000);
}
