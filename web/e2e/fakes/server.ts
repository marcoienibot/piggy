import { createServer, type IncomingMessage, type ServerResponse } from "node:http";
import type { AddressInfo } from "node:net";

/** What can go wrong with the next request that creates a post. */
export type Trouble =
  /** Accepts the post, and never answers. */
  | "hang"
  /** Accepts the post, and closes the connection. */
  | "drop-after"
  /** Closes the connection before it reads the post. */
  | "drop"
  /** Says no, in the way of the service. */
  | "refuse"
  /** There were too many requests. */
  | "limit"
  /** An error of the server, before it accepts the post. */
  | "crash";

export interface Request {
  method: string;
  url: URL;
  headers: IncomingMessage["headers"];
  body: Buffer;
}

export interface Answer {
  status?: number;
  headers?: Record<string, string | string[]>;
  /** Sent as JSON. */
  body?: unknown;
}

/** Stops the answer. The connection is closed, or stays open for ever. */
export class NoAnswer extends Error {
  readonly isClosed: boolean;

  constructor(isClosed: boolean) {
    super("No answer");
    this.isClosed = isClosed;
  }
}

/** A service that only exists on this computer. It must do what the docs of the real one say. */
export abstract class Fake {
  /** Every request that arrived, such as "POST /public/v1/posts". */
  requests: string[] = [];
  /** Happens to the next request that creates a post. */
  trouble: Trouble | undefined;
  readonly #server = createServer((request, response) => this.#respond(request, response));

  protected abstract handle(request: Request): Promise<Answer>;

  async start(port = 0) {
    await new Promise<void>((resolve) => this.#server.listen(port, "127.0.0.1", resolve));
  }

  async stop() {
    this.#server.closeAllConnections();
    await new Promise((resolve) => this.#server.close(resolve));
  }

  get url() {
    return `http://127.0.0.1:${(this.#server.address() as AddressInfo).port}`;
  }

  /** How many requests arrived that have this in their name. */
  count(name: string) {
    return this.requests.filter((request) => request.includes(name)).length;
  }

  /** Takes the trouble away, so that only one request has it. */
  protected takeTrouble(): Trouble | undefined {
    const { trouble } = this;
    this.trouble = undefined;
    if (trouble === "drop") {
      throw new NoAnswer(true);
    }
    return trouble;
  }

  /** The post is accepted by now. */
  protected loseAnswer(trouble: Trouble | undefined) {
    if (trouble === "hang" || trouble === "drop-after") {
      throw new NoAnswer(trouble === "drop-after");
    }
  }

  async #respond(incoming: IncomingMessage, response: ServerResponse) {
    try {
      const chunks: Buffer[] = [];
      for await (const chunk of incoming) {
        chunks.push(chunk);
      }
      const { method = "GET", headers } = incoming;
      const url = new URL(incoming.url ?? "/", this.url);
      this.requests.push(`${method} ${url.pathname}`);
      const answer = await this.handle({ method, url, headers, body: Buffer.concat(chunks) });
      const { status = 200, body } = answer;
      response.writeHead(status, { "Content-Type": "application/json", ...answer.headers });
      response.end(body === undefined ? undefined : JSON.stringify(body));
    } catch (error) {
      if (!(error instanceof NoAnswer)) {
        console.error(error);
        response.writeHead(500).end();
      } else if (error.isClosed) {
        incoming.socket.destroy();
      }
    }
  }
}
