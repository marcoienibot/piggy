import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { buildSchema, GraphQLError, graphql } from "graphql";
import { type Answer, Fake, type Request } from "./server.ts";

const schema = buildSchema(readFileSync(new URL("buffer.graphql", import.meta.url), "utf8"));
const ORGANIZATION = "organization-1";
const ALL_SCOPES = ["account:read", "posts:read", "posts:write", "assets:write"];

/** https://developers.buffer.com/guides/api-limits.md, for the free plan. */
const LIMITS = [
  { window: "15m", quota: 100, seconds: 900 },
  { window: "24h", quota: 600, seconds: 86_400 },
  { window: "30d", quota: 3_000, seconds: 2_592_000 },
];

export interface BufferChannel {
  id: string;
  service: string;
  name: string;
  displayName: string;
  type: string;
  isDisconnected?: boolean;
  isLocked?: boolean;
  isQueuePaused?: boolean;
  hasActiveMemberDevice?: boolean;
  metadata?: { __typename: string } & Record<string, unknown>;
}

interface AssetInput {
  image?: { id?: string; metadata?: { altText: string } };
  video?: { id?: string };
}

/** The part of `CreatePostInput` that Piggy uses. */
interface CreatePostInput {
  channelId: string;
  text?: string;
  mode: "shareNow" | "customScheduled" | "addToQueue" | "shareNext";
  schedulingType: "automatic" | "notification";
  dueAt?: string;
  assets: AssetInput[];
  metadata?: Record<string, Record<string, unknown>>;
}

export interface BufferPost {
  id: string;
  input: CreatePostInput;
  createdAt: Date;
  dueAt: Date;
  /** Why the platform refused it. */
  error?: string;
}

/**
 * Buffer, as its docs describe it: https://developers.buffer.com. It runs the documents of the server
 * against the real schema.
 */
export class FakeBuffer extends Fake {
  /** What each key may do. */
  keys = new Map([["buffer-key", ALL_SCOPES]]);
  channels: BufferChannel[] = [];
  posts: BufferPost[] = [];
  assets = new Map<string, Buffer>();
  scheduledPosts = 10;
  readonly #uploads = new Map<string, { length: number; parts: Buffer[] }>();

  /** The names of the operations that arrived, such as "CreatePost". */
  operations: string[] = [];

  protected async handle(request: Request): Promise<Answer> {
    const key = request.headers.authorization?.replace("Bearer ", "") ?? "";
    const scopes = this.keys.get(key);
    if (!scopes) {
      return { status: 401, body: errors("UNAUTHORIZED", "The API key is missing or not valid.") };
    }
    if (request.url.pathname.startsWith("/uploads")) {
      return this.#upload(request, scopes);
    }
    return { headers: this.#limits(), ...(await this.#graphql(request, scopes)) };
  }

  /** What a platform got. Posts that are due are published. */
  published(service: string) {
    return this.posts.filter(
      (post) => this.#channelOf(post).service === service && statusOf(post) === "sent",
    );
  }

  async #graphql({ body }: Request, scopes: string[]): Promise<Answer> {
    const { query, variables } = JSON.parse(body.toString());
    this.operations.push(/(?:query|mutation) (\w+)/.exec(query)?.[1] ?? "");
    if (query.includes("createPost(") && this.trouble === "limit") {
      this.trouble = undefined;
      return tooManyRequests();
    }
    if (query.includes("createPost(") && this.trouble === "crash") {
      this.trouble = undefined;
      return { status: 502, body: "Bad gateway" };
    }
    const need = (scope: string) => {
      if (!scopes.includes(scope)) {
        const extensions = { code: "FORBIDDEN" };
        throw new GraphQLError(`This API key needs the scope ${scope}.`, { extensions });
      }
    };
    const rootValue = {
      account: () => {
        need("account:read");
        return { organizations: [this.#organization()] };
      },
      channels: () => {
        need("account:read");
        return this.channels.map((channel) => this.#channel(channel));
      },
      posts: ({ first, input }: PostsArgs) => {
        need("posts:read");
        return this.#page(first ?? 20, input);
      },
      post: ({ input }: { input: { id: string } }) => {
        need("posts:read");
        const post = this.posts.find(({ id }) => id === input.id);
        if (!post) {
          throw new GraphQLError("Post not found", { extensions: { code: "NOT_FOUND" } });
        }
        return this.#post(post);
      },
      createPost: ({ input }: { input: CreatePostInput }) => {
        need("posts:write");
        return this.#create(input);
      },
      deletePost: ({ input }: { input: { id: string } }) => {
        need("posts:write");
        return this.#delete(input.id);
      },
    };
    let lost: unknown;
    const result = await graphql({
      schema,
      source: query,
      rootValue,
      variableValues: variables,
      fieldResolver: (source, args, context, info) => {
        try {
          const value = source[info.fieldName];
          return typeof value === "function" ? value(args, context, info) : value;
        } catch (error) {
          lost ??= error instanceof GraphQLError ? undefined : error;
          throw error;
        }
      },
    });
    if (lost) {
      throw lost;
    }
    // A document that does not fit the schema has no data at all.
    return { status: result.data === undefined ? 400 : 200, body: result };
  }

  #create(input: CreatePostInput) {
    const trouble = this.takeTrouble();
    const problem =
      trouble === "refuse"
        ? "This post looks like one that was posted before."
        : this.#check(input);
    if (problem) {
      return { __typename: "InvalidInputError", message: problem };
    }
    const channel = this.channels.find(({ id }) => id === input.channelId);
    const waiting = this.posts.filter(
      (post) => post.input.channelId === channel?.id && statusOf(post) === "scheduled",
    );
    if (input.mode === "customScheduled" && waiting.length >= this.scheduledPosts) {
      const message = `You can schedule ${this.scheduledPosts} posts for a channel in your plan.`;
      return { __typename: "LimitReachedError", message };
    }
    const createdAt = new Date();
    const dueAt = input.dueAt ? new Date(input.dueAt) : createdAt;
    const post = { id: randomUUID(), input, createdAt, dueAt };
    this.posts.push(post);
    this.loseAnswer(trouble);
    return { __typename: "PostActionSuccess", post: this.#post(post) };
  }

  /** The checks that Piggy should have done before. */
  #check({ channelId, text = "", assets, metadata = {}, ...input }: CreatePostInput) {
    const channel = this.channels.find(({ id }) => id === channelId);
    if (!channel || channel.isDisconnected) {
      return "Channel not found or not connected.";
    }
    const { service } = channel;
    const own = metadata[service === "googlebusiness" ? "google" : service] ?? {};
    const missing = assets.map(({ image, video }) => image?.id ?? video?.id ?? "?");
    const [unknown] = missing.filter((id) => !this.assets.has(id));
    const limits: Record<string, number> = { twitter: 280, linkedin: 3_000, bluesky: 300 };
    const required: Record<string, string[]> = {
      facebook: ["type"],
      instagram: ["type", "shouldShareToFeed"],
      pinterest: ["boardServiceId"],
      youtube: input.schedulingType === "automatic" ? ["title", "categoryId"] : [],
    };
    const lacking = (required[service] ?? []).find((name) => own[name] === undefined);
    if (unknown) {
      return `Asset ${unknown} not found.`;
    }
    if (!text.trim() && assets.length === 0) {
      return "Text is required";
    }
    if (text.length > (limits[service] ?? Number.POSITIVE_INFINITY)) {
      return `${channel.displayName} posts cannot exceed ${limits[service]} characters.`;
    }
    if (lacking) {
      return `metadata.${service}.${lacking} is required.`;
    }
    if (own.linkAttachment && assets.length > 0) {
      return "linkAttachment and assets cannot be used together.";
    }
    if (input.mode === "customScheduled" && !(Date.parse(input.dueAt ?? "") > Date.now())) {
      return "The scheduled time must be in the future.";
    }
    if (
      channel.type === "profile" &&
      service === "instagram" &&
      input.schedulingType !== "notification"
    ) {
      return "This channel only supports notifications.";
    }
    return null;
  }

  #delete(id: string) {
    const post = this.posts.find((post) => post.id === id);
    if (!post) {
      return { __typename: "VoidMutationError", message: "Post not found" };
    }
    this.posts = this.posts.filter((other) => other !== post);
    return { __typename: "DeletePostSuccess", id };
  }

  #page(first: number, { filter = {}, sort = [] }: PostsArgs["input"]) {
    const [start, end] = [filter.createdAt?.start, filter.createdAt?.end].map((date) =>
      date ? new Date(date) : undefined,
    );
    const posts = this.posts.filter(
      (post) =>
        (!filter.channelIds || filter.channelIds.includes(post.input.channelId)) &&
        (!filter.status || filter.status.includes(statusOf(post))) &&
        (!start || post.createdAt >= start) &&
        (!end || post.createdAt <= end),
    );
    const [{ field, direction } = { field: "createdAt", direction: "desc" } as const] = sort;
    const sign = direction === "asc" ? 1 : -1;
    const edges = posts
      .toSorted((a, b) => sign * (a[field].getTime() - b[field].getTime()))
      .slice(0, first)
      .map((post) => ({ cursor: post.id, node: this.#post(post) }));
    return { edges, pageInfo: { hasNextPage: posts.length > first, hasPreviousPage: false } };
  }

  #post(post: BufferPost) {
    const { id, input, createdAt, dueAt, error } = post;
    const status = statusOf(post);
    const isSent = status === "sent" && input.schedulingType === "automatic";
    return {
      id,
      text: input.text ?? "",
      status,
      channelId: input.channelId,
      createdAt: createdAt.toISOString(),
      dueAt: dueAt.toISOString(),
      sentAt: status === "sent" ? dueAt.toISOString() : null,
      externalLink: isSent ? `https://${this.#channelOf(post).service}.example/${id}` : null,
      error: error ? { message: error } : null,
      schedulingType: input.schedulingType,
      shareMode: input.mode,
      sharedNow: input.mode === "shareNow",
      isCustomScheduled: input.mode === "customScheduled",
      notificationStatus: status === "sent" && !isSent ? "notified" : null,
      via: "api",
    };
  }

  #channelOf({ input }: BufferPost) {
    return this.channels.find(({ id }) => id === input.channelId) as BufferChannel;
  }

  #channel(channel: BufferChannel) {
    return {
      isDisconnected: false,
      isLocked: false,
      isQueuePaused: false,
      hasActiveMemberDevice: true,
      metadata: null,
      organizationId: ORGANIZATION,
      serviceId: channel.id,
      ...channel,
    };
  }

  #organization() {
    const limits = { scheduledPosts: this.scheduledPosts };
    return { id: ORGANIZATION, name: "Acme", limits, ownerEmail: "" };
  }

  /** https://developers.buffer.com/guides/hosting-media.md, which follows https://tus.io. */
  #upload({ method, url, headers, body }: Request, granted: string[]): Answer {
    if (!granted.includes("assets:write")) {
      const requiredScopes = ["assets:write"];
      const refusal = { error: "insufficient_scope", requiredScopes, grantedScopes: granted };
      return { status: 403, body: refusal };
    }
    const id = method === "POST" ? randomUUID() : (url.pathname.split("/").at(-1) ?? "");
    if (method === "POST") {
      const metadata = String(headers["upload-metadata"]);
      if (!metadata.includes("organizationId")) {
        return { status: 400, body: { error: "organizationId is required" } };
      }
      this.#uploads.set(id, { length: Number(headers["upload-length"]), parts: [] });
    }
    const upload = this.#uploads.get(id);
    if (!upload) {
      return { status: 404, body: { error: "not_found" } };
    }
    const offset = Buffer.concat(upload.parts).length;
    if (method === "PATCH" && Number(headers["upload-offset"]) !== offset) {
      return { status: 409, body: { error: "offset_mismatch" } };
    }
    upload.parts.push(body);
    const file = Buffer.concat(upload.parts);
    const more = { "Tus-Resumable": "1.0.0", "Upload-Offset": String(file.length) };
    if (file.length < upload.length || method === "HEAD") {
      const Location = `${this.url}/uploads/${id}`;
      return { status: method === "POST" ? 201 : 204, headers: { ...more, Location } };
    }
    this.assets.set(id, file);
    const asset = {
      id,
      type: "image",
      status: "ready",
      size: file.length,
      source: "",
      thumbnail: "",
    };
    return { status: method === "POST" ? 201 : 200, headers: more, body: asset };
  }

  #limits() {
    const used = this.count("POST /");
    return {
      RateLimit: LIMITS.map(
        ({ window, quota, seconds }) =>
          `"${window}"; r=${Math.max(quota - used, 0)}; t=${seconds - 3}`,
      ),
      "RateLimit-Policy": LIMITS.map(
        ({ window, quota, seconds }) => `"${window}"; q=${quota}; w=${seconds}`,
      ),
    };
  }
}

interface PostsFilter {
  channelIds?: string[];
  status?: string[];
  createdAt?: { start?: string; end?: string };
}

interface PostsArgs {
  first?: number;
  input: {
    organizationId: string;
    filter?: PostsFilter;
    sort?: { field: "createdAt" | "dueAt"; direction: "asc" | "desc" }[];
  };
}

function statusOf({ dueAt, error }: BufferPost) {
  if (dueAt.getTime() > Date.now()) {
    return "scheduled";
  }
  return error ? "error" : "sent";
}

function errors(code: string, message: string) {
  return { errors: [{ message, extensions: { code } }], data: null };
}

function tooManyRequests(): Answer {
  const extensions = { code: "RATE_LIMIT_EXCEEDED", window: "15m" };
  const body = { errors: [{ message: "Too many requests", extensions }] };
  return { status: 429, headers: { "Retry-After": "600" }, body };
}
