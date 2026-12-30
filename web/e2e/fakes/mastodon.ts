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
    const [version, resource, id = "", more] = url.pathname.replace(/^\/api\//, "").split("/");
    const name = `${method} ${version}/${resource}`;
    if (name === "GET v2/instance") {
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
      case "GET v1/apps":
        return { body: { name: token.application, website: null, scopes: token.scopes } };
      case "GET v1/accounts":
        return id === "verify_credentials"
          ? may(PROFILE, () => ({ body: this.accounts.find(({ id }) => id === token.account) }))
          : may(READ_POSTS, () => this.#list(id, token, url.searchParams));
      case "POST v2/media":
        return may(WRITE_FILES, () => this.#upload(request));
      case "GET v1/media":
        return this.#files.has(id) ? { body: { id } } : notFound();
      case "POST v1/statuses":
        return may(WRITE_POSTS, () =>
          this.#create(token, String(headers["idempotency-key"]), JSON.parse(body.toString())),
        );
      case "GET v1/statuses":
        return may(READ_POSTS, () => this.#read(id, token, more));
      default:
        return notFound();
    }
  }

  #instance({ hostname }: URL) {
    const statuses = {
      max_characters: this.maxCharacters,
      max_media_attachments: 4,
      characters_reserved_per_url: 23,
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
    this.#files.set(id, { id, content, mime: file.type, description });
    return { body: { id, type: file.type.split("/")[0], description } };
  }

  #create(token: MastodonToken, key: string, form: StatusForm): Answer {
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
    const before = this.#keys.get(`${account} ${key}`);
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
    this.#keys.set(`${account} ${key}`, toot.id);
    this.loseAnswer(trouble);
    return { body: this.#status(toot, token) };
  }

  /** The checks that Piggy should have done before. */
  #problemWith(text: string, warning: string, files: (MastodonFile | undefined)[]) {
    const length = [...new Intl.Segmenter().segment(warning + text)].length;
    if (files.includes(undefined)) {
      return "The media could not be found";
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
    const toots = this.toots.filter((toot) => toot.account === account);
    const latest = toots.toReversed().slice(0, limit);
    return { body: latest.map((toot) => this.#status(toot, token)) };
  }

  #read(id: string, token: MastodonToken, more?: string): Answer {
    const toot = this.toots.find((toot) => toot.id === id);
    if (!toot) {
      return notFound();
    }
    const source = { id, text: toot.text, spoiler_text: toot.warning };
    return { body: more === "source" ? source : this.#status(toot, token) };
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
