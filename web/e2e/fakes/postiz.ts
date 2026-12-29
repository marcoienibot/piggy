import { randomUUID } from "node:crypto";
import { type Answer, Fake, type Request } from "./server.ts";

export interface PostizTool {
  methodName: string;
  description: string;
  dataSchema: { key: string; type: string; description: string }[];
  /** What it answers. */
  run: (data: Record<string, string>) => unknown;
}

export interface PostizChannel {
  id: string;
  identifier: string;
  name: string;
  profile: string;
  disabled?: boolean;
  refreshNeeded?: boolean;
  maxLength: number;
  /** A JSON schema, or a sentence if there are no settings. */
  settings: { type: "object"; properties: object; required: string[] } | string;
  tools: PostizTool[];
}

interface CreateBody {
  type: "now" | "schedule" | "draft";
  date: string;
  posts: {
    integration: { id: string };
    value: { content: string; image: { id: string; path: string; alt?: string }[] }[];
    settings: { __type: string } & Record<string, unknown>;
  }[];
}

export interface PostizPost {
  id: string;
  channel: PostizChannel;
  value: CreateBody["posts"][number]["value"];
  settings: Record<string, unknown>;
  publishDate: Date;
  failure?: Failure;
}

/** A post that is due and has the state `ERROR`, which does not always mean that it is not out. */
export interface Failure {
  /** `null`: Postiz has no explanation. */
  error: string | null;
  /** The first post of a thread can be out when another one fails. */
  releaseURL?: string;
}

const API = "/public/v1";
const MEDIA = /\.(png|jpg|jpeg|gif|webp|mp4)$/;

/** A Postiz of one's own, as its docs describe the public API: https://docs.postiz.com/public-api. */
export class FakePostiz extends Fake {
  key = "postiz-key";
  channels: PostizChannel[] = [];
  posts: PostizPost[] = [];
  files = new Map<string, Buffer>();

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers, body } = request;
    if (!url.pathname.startsWith(`${API}/`)) {
      // The web app of Postiz answers everything else.
      return { status: 404, body: { message: `Cannot ${method} ${url.pathname}` } };
    }
    if (headers.authorization !== this.key) {
      const msg = headers.authorization ? "Invalid API key" : "No API Key found";
      return { status: 401, body: { msg } };
    }
    const [resource, id = ""] = url.pathname.slice(API.length + 1).split("/");
    switch (`${method} ${resource}`) {
      case "GET is-connected":
        return { body: { connected: true } };
      case "GET me":
        return { body: { organization: { id: "organization-1", name: "Acme" }, user: null } };
      case "GET integrations":
        return { body: this.channels.map(integrationOf) };
      case "GET integration-settings":
        return this.#settings(id);
      case "POST integration-trigger":
        return this.#trigger(id, JSON.parse(body.toString()));
      case "POST upload":
        return this.#upload(request);
      case "POST posts":
        return this.#create(JSON.parse(body.toString()));
      case "GET posts":
        return this.#list(url.searchParams);
      case "DELETE posts":
        return this.#delete(id);
      default:
        return { status: 404, body: { message: `Cannot ${method} ${url.pathname}` } };
    }
  }

  /** What a platform got. Posts that are due are published. */
  published(identifier: string) {
    return this.posts.filter(
      (post) => post.channel.identifier === identifier && outcomeOf(post).state === "PUBLISHED",
    );
  }

  #settings(id: string): Answer {
    const channel = this.#channel(id);
    if (!channel) {
      return { status: 404, body: { message: "Integration not found" } };
    }
    const { maxLength, settings, tools } = channel;
    const withoutRun = tools.map(({ run, ...tool }) => tool);
    return { body: { output: { rules: "", maxLength, settings, tools: withoutRun } } };
  }

  #trigger(id: string, request: { methodName: string; data: Record<string, string> }): Answer {
    const tool = this.#channel(id)?.tools.find(
      ({ methodName }) => methodName === request.methodName,
    );
    if (!tool) {
      return { status: 400, body: { message: "Tool not found" } };
    }
    return { status: 201, body: { output: tool.run(request.data) } };
  }

  async #upload({ headers, body }: Request): Promise<Answer> {
    const type = String(headers["content-type"]);
    const form = await new Response(new Uint8Array(body), {
      headers: { "Content-Type": type },
    }).formData();
    const file = form.get("file") as File | null;
    if (!file || !MEDIA.test(file.name)) {
      return badRequest("Unsupported file type.");
    }
    const id = randomUUID();
    const path = `${this.url}/uploads/${id}${file.name.match(MEDIA)?.[0]}`;
    this.files.set(path, Buffer.from(await file.arrayBuffer()));
    return { status: 201, body: { id, name: file.name, path } };
  }

  #create({ type, date, posts }: CreateBody): Answer {
    const trouble = this.takeTrouble();
    if (trouble === "limit") {
      return { status: 429, body: { message: "ThrottlerException: Too Many Requests" } };
    }
    if (trouble === "crash") {
      return { status: 502, body: "Bad gateway" };
    }
    if (trouble === "refuse") {
      return badRequest("Your post should have at least one more word.");
    }
    const created: PostizPost[] = [];
    for (const { integration, value, settings } of posts) {
      const channel = this.#channel(integration.id);
      if (!channel) {
        return badRequest("Integration not found.");
      }
      const problem = problemWith(channel, value, settings);
      if (problem) {
        return badRequest(problem);
      }
      const now = new Date();
      const publishDate = type === "now" ? new Date(now.setSeconds(0, 0)) : new Date(date);
      created.push({ id: randomUUID(), channel, value, settings, publishDate });
    }
    this.posts.push(...created);
    this.loseAnswer(trouble);
    return {
      status: 201,
      body: created.map(({ id, channel }) => ({ postId: id, integration: channel.id })),
    };
  }

  #list(params: URLSearchParams): Answer {
    const [start, end] = ["startDate", "endDate"].map((name) => new Date(params.get(name) ?? ""));
    const posts = this.posts.filter(
      ({ publishDate }) => start && end && publishDate >= start && publishDate <= end,
    );
    const body = posts.map((post) => ({
      id: post.id,
      content: post.value[0]?.content ?? "",
      publishDate: post.publishDate.toISOString(),
      ...outcomeOf(post),
      integration: {
        id: post.channel.id,
        providerIdentifier: post.channel.identifier,
        name: post.channel.name,
      },
      settings: post.settings,
      group: post.id,
    }));
    return { body: { posts: body, total: body.length, hasMore: false } };
  }

  #delete(id: string): Answer {
    if (!this.posts.some((post) => post.id === id)) {
      return { status: 404, body: { message: "Post not found", statusCode: 404 } };
    }
    this.posts = this.posts.filter((post) => post.id !== id);
    return { body: { id } };
  }

  #channel(id: string) {
    return this.channels.find((channel) => channel.id === id);
  }
}

function integrationOf(channel: PostizChannel) {
  const { id, name, identifier, profile, disabled = false, refreshNeeded = false } = channel;
  const picture = "https://postiz.example/no-picture.jpg";
  return { id, name, identifier, profile, picture, disabled, refreshNeeded, customer: null };
}

/** Postiz checks the settings against its schema, and the text with the rules of the platform. */
function problemWith(
  { identifier, maxLength, settings: schema }: PostizChannel,
  value: PostizPost["value"],
  settings: Record<string, unknown>,
) {
  if (settings.__type !== identifier) {
    return "posts.0.settings.__type must be the provider of the integration";
  }
  const required = typeof schema === "string" ? [] : schema.required;
  const missing = required.find((name) => settings[name] === undefined);
  if (missing) {
    return `posts.0.settings.${missing} should not be null or undefined`;
  }
  const wrong = value.flatMap(({ image }) => image).find(({ path }) => !MEDIA.test(path));
  if (wrong) {
    return "posts.0.value.0.image.0.path must be a valid file";
  }
  const text = value[0]?.content.replace(/<[^>]*>/g, "") ?? "";
  return text.length > maxLength ? `The text is longer than ${maxLength} characters.` : null;
}

function outcomeOf({ id, channel, publishDate, failure }: PostizPost) {
  if (publishDate.getTime() > Date.now()) {
    return { state: "QUEUE", releaseURL: null, error: null };
  }
  return failure
    ? { state: "ERROR", releaseURL: null, ...failure }
    : {
        state: "PUBLISHED",
        releaseURL: `https://${channel.identifier}.example/${id}`,
        error: null,
      };
}

function badRequest(message: string): Answer {
  return { status: 400, body: { message: [message], error: "Bad Request", statusCode: 400 } };
}
