import { randomUUID } from "node:crypto";
import { type Answer, Fake, type Request } from "./server.ts";

/** An access token of an application, which belongs to one account. */
export interface MastodonToken {
  account: string;
  application: string;
  scopes: string[];
}

export interface MastodonAccount {
  id: string;
  username: string;
  display_name: string;
}

export interface Toot {
  id: string;
  account: string;
  application: string;
  text: string;
  warning: string;
  visibility: string;
  reply_to: string | null;
  files: MastodonFile[];
  createdAt: Date;
}

interface MastodonFile {
  id: string;
  content: Buffer;
  mime: string;
  description: string;
  /** Still being converted. */
  isProcessing: boolean;
}

/** The part of the form for a new post that Piggy uses. */
interface StatusForm {
  status?: string;
  media_ids?: string[];
  in_reply_to_id?: string;
  visibility?: string;
  spoiler_text?: string;
}

/** What a request needs. Each one is enough. */
const PROFILE = ["profile", "read:accounts", "read"];
const READ_POSTS = ["read:statuses", "read"];
const WRITE_POSTS = ["write:statuses", "write"];
const WRITE_FILES = ["write:media", "write"];

const CHARACTERS_PER_LINK = 23;

/** A Mastodon server, as its docs describe it: https://docs.joinmastodon.org/client/intro/. */
export class FakeMastodon extends Fake {
  tokens = new Map<string, MastodonToken>();
  accounts: MastodonAccount[] = [];
  /** The oldest one comes first. */
  toots: Toot[] = [];
  maxCharacters = 500;
  /** By the account and the key. A real server forgets them after an hour. */
  readonly #keys = new Map<string, string>();
  /** Those that no post has yet. */
  readonly #files = new Map<string, MastodonFile>();

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers, body } = request;
    // An id is a number here, or a UUID.
    const isId = (part: string) => /^\d+$|-/.test(part);
    const parts = url.pathname.split("/");
    const id = parts.find(isId) ?? "";
    const name = `${method} ${parts.map((part) => (isId(part) ? ":id" : part)).join("/")}`;
    if (name === "GET /api/v2/instance") {
      return { body: this.#instance(url) };
    }
    const token = this.tokens.get(headers.authorization?.replace("Bearer ", "") ?? "");
    if (!token) {
      return refusal(401, "The access token is invalid");
    }
    const may = (scopes: string[], answer: () => Answer | Promise<Answer>) =>
      token.scopes.some((scope) => scopes.includes(scope))
        ? answer()
        : refusal(403, "This action is outside the authorized scopes");
    switch (name) {
      case "GET /api/v1/apps/verify_credentials":
        return { body: { name: token.application, website: null, scopes: token.scopes } };
      case "GET /api/v1/accounts/verify_credentials":
        return may(PROFILE, () => ({ body: this.accounts.find(({ id }) => id === token.account) }));
      case "GET /api/v1/accounts/:id/statuses":
        return may(READ_POSTS, () => this.#list(id, token, url.searchParams));
      case "POST /api/v2/media":
        return may(WRITE_FILES, () => this.#upload(request));
      case "GET /api/v1/media/:id":
        return may(WRITE_FILES, () => this.#fileState(id));
      case "POST /api/v1/statuses": {
        const key = headers["idempotency-key"] as string | undefined;
        return may(WRITE_POSTS, () => this.#create(token, key, JSON.parse(body.toString())));
      }
      case "GET /api/v1/statuses/:id":
        return may(READ_POSTS, () => this.#read(id, (toot) => this.#status(toot, token)));
      case "GET /api/v1/statuses/:id/source":
        return may(READ_POSTS, () =>
          this.#read(id, ({ text, warning }) => ({ id, text, spoiler_text: warning })),
        );
      default:
        return notFound();
    }
  }

  #instance({ hostname }: URL) {
    const statuses = {
      max_characters: this.maxCharacters,
      max_media_attachments: 4,
      characters_reserved_per_url: CHARACTERS_PER_LINK,
    };
    return { domain: hostname, version: "5.0.4", configuration: { statuses } };
  }

  async #upload({ headers, body }: Request): Promise<Answer> {
    const type = String(headers["content-type"]);
    const form = await new Response(new Uint8Array(body), {
      headers: { "Content-Type": type },
    }).formData();
    const file = form.get("file") as File | null;
    if (!file || !/^(image|video)\//.test(file.type)) {
      return refusal(422, "Validation failed: File content type is invalid");
    }
    const id = randomUUID();
    const content = Buffer.from(await file.arrayBuffer());
    const description = String(form.get("description") ?? "");
    const isProcessing = file.type.startsWith("video/");
    this.#files.set(id, { id, content, mime: file.type, description, isProcessing });
    const answer = { id, type: file.type.split("/")[0], description };
    return { status: isProcessing ? 202 : 200, body: answer };
  }

  /** Converting a video takes until somebody has asked for it once. */
  #fileState(id: string): Answer {
    const file = this.#files.get(id);
    if (!file) {
      return notFound();
    }
    const status = file.isProcessing ? 206 : 200;
    file.isProcessing = false;
    return { status, body: { id } };
  }

  #create(token: MastodonToken, key: string | undefined, form: StatusForm): Answer {
    const trouble = this.takeTrouble();
    if (trouble === "limit") {
      return tooManyRequests();
    }
    if (trouble === "crash") {
      return refusal(503, "This action could not be completed");
    }
    if (trouble === "refuse") {
      return refusal(422, "Validation failed: Text is not what this server wants to have");
    }
    const { account, application } = token;
    const before = key && this.#keys.get(`${account} ${key}`);
    if (before) {
      const toot = this.toots.find(({ id }) => id === before);
      return toot ? { body: this.#status(toot, token) } : notFound();
    }
    const { status = "", spoiler_text = "", visibility = "public", in_reply_to_id = null } = form;
    const files = (form.media_ids ?? []).map((id) => this.#files.get(id));
    if (in_reply_to_id && !this.toots.some(({ id }) => id === in_reply_to_id)) {
      return notFound();
    }
    const problem = this.#problemWith(status.trim(), spoiler_text, files);
    if (problem) {
      return refusal(422, `Validation failed: ${problem}`);
    }
    const toot: Toot = {
      id: String(this.toots.length + 1),
      account,
      application,
      text: status.trim(),
      warning: spoiler_text,
      visibility,
      reply_to: in_reply_to_id,
      files: files.filter((file) => file !== undefined),
      createdAt: new Date(),
    };
    // A file works for one post.
    for (const { id } of toot.files) {
      this.#files.delete(id);
    }
    this.toots.push(toot);
    if (key) {
      this.#keys.set(`${account} ${key}`, toot.id);
    }
    this.loseAnswer(trouble);
    return { body: this.#status(toot, token) };
  }

  /** The checks that Piggy should have done before. */
  #problemWith(text: string, warning: string, files: (MastodonFile | undefined)[]) {
    // Every link counts as much, and mentions count without their server.
    const counted = text
      .replaceAll(/https?:\/\/\S+/g, "x".repeat(CHARACTERS_PER_LINK))
      .replaceAll(/(@\w+)@[\w.-]*\w/g, "$1");
    const length = [...new Intl.Segmenter().segment(warning + counted)].length;
    if (files.includes(undefined)) {
      return "The media could not be found";
    }
    if (files.some((file) => file?.isProcessing)) {
      return "Cannot attach files that have not finished processing";
    }
    if (
      files.length > 4 ||
      (files.length > 1 && files.some((file) => file?.mime.startsWith("v")))
    ) {
      return "Cannot attach these files to one post";
    }
    if (!text && files.length === 0) {
      return "Text can't be blank";
    }
    return length > this.maxCharacters
      ? `Text character limit of ${this.maxCharacters} exceeded`
      : null;
  }

  #list(account: string, token: MastodonToken, params: URLSearchParams): Answer {
    const limit = Math.min(Number(params.get("limit") ?? 20), 40);
    const toots = this.toots.filter((toot) => toot.account === account).toReversed();
    const start = toots.findIndex(({ id }) => id === params.get("max_id")) + 1;
    const latest = toots.slice(start, start + limit);
    return { body: latest.map((toot) => this.#status(toot, token)) };
  }

  #read(id: string, answer: (toot: Toot) => object): Answer {
    const toot = this.toots.find((toot) => toot.id === id);
    return toot ? { body: answer(toot) } : notFound();
  }

  #status(toot: Toot, token: MastodonToken) {
    const { id, account, application, text, warning, visibility, reply_to, files } = toot;
    const username = this.accounts.find(({ id }) => id === account)?.username;
    return {
      id,
      created_at: toot.createdAt.toISOString(),
      in_reply_to_id: reply_to,
      visibility,
      spoiler_text: warning,
      content: `<p>${text.replaceAll("&", "&amp;").replaceAll("<", "&lt;")}</p>`,
      url: `https://mastodon.example/@${username}/${id}`,
      media_attachments: files.map(({ id, description }) => ({ id, description })),
      // Only the author sees it.
      ...(account === token.account && { application: { name: application, website: null } }),
    };
  }
}

function refusal(status: number, error: string): Answer {
  return { status, body: { error } };
}

function notFound() {
  return refusal(404, "Record not found");
}

/** https://docs.joinmastodon.org/api/rate-limits/ */
function tooManyRequests(): Answer {
  const headers = {
    "X-RateLimit-Limit": "300",
    "X-RateLimit-Remaining": "0",
    "X-RateLimit-Reset": new Date(Date.now() + 600_000).toISOString(),
  };
  return { ...refusal(429, "Too many requests"), headers };
}
