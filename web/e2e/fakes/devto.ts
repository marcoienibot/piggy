import { type Answer, Fake, type Request } from "./server.ts";

export interface DevtoUser {
  id: number;
  username: string;
  name: string;
}

export interface Article {
  id: number;
  user: number;
  title: string;
  body: string;
  tags: string[];
  cover: string | null;
  description: string | null;
  series: string | null;
  canonical: string | null;
  disclosure: string | null;
  createdAt: Date;
  /** Missing for a draft. It can also be a time that is still to come. */
  publishedAt?: Date;
}

/** The part of the form for an article that Piggy uses. */
interface ArticleForm {
  title?: string;
  body_markdown?: string;
  published?: boolean;
  tags?: string[];
  main_image?: string | null;
  description?: string | null;
  series?: string | null;
  canonical_url?: string | null;
  ai_disclosure_level?: string | null;
}

const LEVELS = ["not_disclosed", "no_ai", "some_ai", "fully_autonomous"];
const IMAGES_PER_HOUR = 10;

/** Dev.to, as its docs describe it: https://developers.forem.com/api/v1. */
export class FakeDevto extends Fake {
  /** By their API keys. */
  users = new Map<string, DevtoUser>();
  /** The oldest one comes first. */
  articles: Article[] = [];
  /** The images by their addresses. */
  readonly images = new Map<string, Buffer>();
  /** In Unix seconds. */
  #lastChange = 0;

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers, body } = request;
    if (headers.accept !== "application/vnd.forem.api-v1+json") {
      return refusal(400, "This is not version 1 of the API");
    }
    if (method !== "GET" && this.#isTooFast()) {
      return { status: 429, headers: { "Retry-After": "1" }, body: "Retry later" };
    }
    const user = this.users.get(String(headers["api-key"]));
    if (!user) {
      return refusal(401, "unauthorized");
    }
    const id = Number(/\/(\d+)$/.exec(url.pathname)?.[1]);
    const form = () => (JSON.parse(body.toString()) as { article: ArticleForm }).article;
    switch (`${method} ${url.pathname.replace(/\d+$/, ":id")}`) {
      case "GET /api/users/me":
        return { body: { type_of: "user", ...user } };
      case "POST /api/images":
        return this.#upload(request);
      case "GET /api/articles/me/all":
        return this.#list(user, url.searchParams);
      case "POST /api/articles":
        return this.#create(user, form());
      case "PUT /api/articles/:id":
        return this.#update(user, id, form());
      default:
        return refusal(404, "not found");
    }
  }

  /** It takes one change in each second. */
  #isTooFast() {
    const second = Math.floor(Date.now() / 1000);
    const isTooFast = second === this.#lastChange;
    this.#lastChange = second;
    return isTooFast;
  }

  async #upload({ headers, body }: Request): Promise<Answer> {
    const type = String(headers["content-type"]);
    const form = await new Response(new Uint8Array(body), {
      headers: { "Content-Type": type },
    }).formData();
    const image = form.get("image") as File | null;
    if (!image?.type.startsWith("image/")) {
      return refusal(422, "image is required");
    }
    if (this.images.size === IMAGES_PER_HOUR) {
      return { ...refusal(429, "Rate limit reached"), headers: { "Retry-After": "3600" } };
    }
    const url = `https://dev-to-uploads.example/${this.images.size + 1}.png`;
    this.images.set(url, Buffer.from(await image.arrayBuffer()));
    return { status: 201, body: { url } };
  }

  /** The drafts come first, and then the ones with a time that is still to come. */
  #list(user: DevtoUser, params: URLSearchParams): Answer {
    const time = ({ publishedAt }: Article) => publishedAt?.getTime() ?? Number.MAX_VALUE;
    const own = this.articles.filter((article) => article.user === user.id);
    const latest = own.toSorted((a, b) => time(b) - time(a) || b.id - a.id);
    const size = Math.min(Number(params.get("per_page") ?? 30), 1000);
    return { body: latest.slice(0, size).map((article) => this.#answer(article)) };
  }

  #create(user: DevtoUser, form: ArticleForm): Answer {
    const article: Article = {
      id: 1000 + this.articles.length,
      user: user.id,
      title: "",
      body: "",
      tags: [],
      cover: null,
      description: null,
      series: null,
      canonical: null,
      disclosure: null,
      createdAt: new Date(),
    };
    const answer = this.#change(article, form);
    if (answer) {
      return answer;
    }
    this.articles.push(article);
    return { status: 201, body: this.#answer(article) };
  }

  #update(user: DevtoUser, id: number, form: ArticleForm): Answer {
    const article = this.articles.find((one) => one.id === id && one.user === user.id);
    if (!article) {
      return refusal(404, "not found");
    }
    const trouble = form.published ? this.takeTrouble() : undefined;
    if (trouble === "limit") {
      return { status: 429, headers: { "Retry-After": "600" }, body: "Retry later" };
    }
    if (trouble === "crash") {
      return { status: 503, body: "Something went wrong" };
    }
    if (trouble === "refuse") {
      return refusal(422, "Title is not what this community wants to have");
    }
    const answer = this.#change(article, form);
    if (answer) {
      return answer;
    }
    this.loseAnswer(trouble);
    return { body: this.#answer(article) };
  }

  /** Changes what is in the form. Returns the problem with it, which Piggy should have found before. */
  #change(article: Article, form: ArticleForm): Answer | null {
    const { title = article.title, body_markdown = article.body, tags = article.tags } = form;
    const level = form.ai_disclosure_level;
    const problem =
      (!title.trim() && "Title can't be blank") ||
      (title.replaceAll(/\s/g, "").length > 128 &&
        "Title is too long (maximum is 128 characters)") ||
      (!body_markdown.trim() && "Body markdown can't be blank") ||
      // The settings in it would count instead of those in the form.
      (/^\s*---/.test(body_markdown) && "The text starts with settings") ||
      (tags.length > 4 && "exceed the maximum of 4 tags") ||
      (tags.some((tag) => !/^[\p{L}\p{N}]{1,30}$/u.test(tag)) &&
        "contains non-alphanumeric characters") ||
      (level && !LEVELS.includes(level) && "ai_disclosure_level is not known");
    if (problem) {
      return refusal(422, problem);
    }
    const kept = <T>(value: T | undefined, before: T) => (value === undefined ? before : value);
    Object.assign(article, {
      title,
      body: body_markdown,
      tags,
      cover: kept(form.main_image, article.cover),
      description: kept(form.description, article.description),
      series: kept(form.series, article.series),
      canonical: kept(form.canonical_url, article.canonical),
      disclosure: kept(level, article.disclosure),
    });
    if (form.published) {
      article.publishedAt ??= new Date();
    }
    return null;
  }

  #answer({ id, user, title, body, cover, publishedAt }: Article) {
    const name = [...this.users.values()].find((one) => one.id === user)?.username;
    const words = title.toLowerCase().replaceAll(/[^a-z0-9]+/g, "-");
    // A draft gets the final one when it is published.
    const slug = publishedAt ? `${words}-${id.toString(36)}` : `${words}-temp-slug-${id}`;
    return {
      type_of: "article",
      id,
      title,
      slug,
      url: `https://dev.example/${name}/${slug}`,
      published: publishedAt !== undefined,
      published_at: publishedAt?.toISOString() ?? null,
      body_markdown: body,
      cover_image: cover,
    };
  }
}

function refusal(status: number, error: string): Answer {
  return { status, body: { error, status } };
}
