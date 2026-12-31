import { type Answer, Fake, type Request } from "./server.ts";

export interface WordPressUser {
  id: number;
  username: string;
  /** As WordPress shows it, with spaces. */
  password: string;
  canPublish: boolean;
}

export interface WordPressPost {
  id: number;
  author: number;
  status: string;
  slug: string;
  title: string;
  content: string;
  excerpt: string;
  categories: number[];
  tags: number[];
  featured_media: number;
  /** Missing for a draft. */
  publishedAt?: Date;
}

export interface WordPressFile {
  id: number;
  mime: string;
  content: Buffer;
  altText: string;
}

type PostForm = Partial<Omit<WordPressPost, "id" | "author" | "publishedAt">>;

const DEFAULT_CATEGORY = 1;

/** A site with WordPress, as its docs describe it: https://developer.wordpress.org/rest-api/. */
export class FakeWordPress extends Fake {
  name = "Acme &amp; Friends";
  users: WordPressUser[] = [];
  /** The oldest one comes first. */
  posts: WordPressPost[] = [];
  /** By their ids. */
  readonly categories = new Map([[DEFAULT_CATEGORY, "Uncategorized"]]);
  readonly tags = new Map<number, string>();
  readonly files: WordPressFile[] = [];

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers, body } = request;
    const [, route] = /^\/wp-json(\/.*)$/.exec(url.pathname) ?? [];
    if (!route) {
      return { status: 404, body: "<html>Page not found</html>" };
    }
    if (route === "/") {
      return { body: this.#index() };
    }
    const user = this.#userOf(headers.authorization);
    if (user === null) {
      const message =
        "<strong>Error:</strong> The provided password is an invalid application password.";
      return refusal(401, "incorrect_password", message);
    }
    if (!user) {
      return refusal(401, "rest_not_logged_in", "You are not currently logged in.");
    }
    const id = Number(/\/(\d+)$/.exec(route)?.[1]);
    const form = () => JSON.parse(body.toString()) as PostForm & { name?: string };
    switch (`${method} ${route.replace(/\d+$/, ":id")}`) {
      case "GET /wp/v2/users/me":
        return { body: describeUser(user) };
      case "GET /wp/v2/categories": {
        const known = [...this.categories].map(([id, name]) => ({ id, name }));
        return { body: known };
      }
      case "POST /wp/v2/tags":
        return this.#addTag(form().name ?? "");
      case "POST /wp/v2/media":
        return this.#upload(request);
      case "GET /wp/v2/media": {
        const wanted = (url.searchParams.get("include") ?? "").split(",").map(Number);
        return {
          body: this.files.filter(({ id }) => wanted.includes(id)).map(({ id }) => ({ id })),
        };
      }
      case "GET /wp/v2/posts":
        return this.#list(url.searchParams);
      case "POST /wp/v2/posts":
        return this.#create(user, form());
      case "GET /wp/v2/posts/:id":
        return this.#withPost(id, (post) => ({ body: this.#answer(post) }));
      case "POST /wp/v2/posts/:id":
        return this.#withPost(id, (post) => this.#update(post, form()));
      default:
        return refusal(404, "rest_no_route", "No route was found matching the URL.");
    }
  }

  #index() {
    const authorization = "https://blog.example/wp-admin/authorize-application.php";
    return {
      name: this.name,
      home: "https://blog.example",
      url: "https://blog.example",
      namespaces: ["oembed/1.0", "wp/v2"],
      authentication: { "application-passwords": { endpoints: { authorization } } },
    };
  }

  /** `null` if the login is wrong, and `undefined` if there is none. */
  #userOf(header: string | undefined): WordPressUser | null | undefined {
    if (!header?.startsWith("Basic ")) {
      return undefined;
    }
    const [name, password = ""] = Buffer.from(header.slice(6), "base64").toString().split(":");
    const plain = (text: string) => text.replaceAll(/[^a-z0-9]/gi, "");
    const users = this.users.filter(({ username }) => username === name);
    return users.find((user) => plain(user.password) === plain(password)) ?? null;
  }

  #addTag(typed: string): Answer {
    const name = withoutTags(typed);
    const known = [...this.tags].find(([, tag]) => tag.toLowerCase() === name.toLowerCase());
    if (known) {
      const data = { status: 400, term_id: known[0] };
      const message = "A term with the name provided already exists in this taxonomy.";
      return { status: 400, body: { code: "term_exists", message, data } };
    }
    const id = 20 + this.tags.size;
    this.tags.set(id, name);
    return { status: 201, body: { id, name } };
  }

  async #upload({ headers, body }: Request): Promise<Answer> {
    const type = String(headers["content-type"]);
    const form = await new Response(new Uint8Array(body), {
      headers: { "Content-Type": type },
    }).formData();
    const file = form.get("file") as File | null;
    if (!file || !/^(image|video)\//.test(file.type)) {
      const message = "Sorry, you are not allowed to upload this file type.";
      return refusal(500, "rest_upload_unknown_error", message);
    }
    const id = 50 + this.files.length;
    const content = Buffer.from(await file.arrayBuffer());
    const altText = String(form.get("alt_text") ?? "");
    this.files.push({ id, mime: file.type, content, altText });
    return { status: 201, body: { id, source_url: `https://blog.example/files/${id}` } };
  }

  #list(params: URLSearchParams): Answer {
    const status = params.get("status") ?? "publish";
    const [slug, author] = [params.get("slug"), params.get("author")];
    const isListed = (post: WordPressPost) =>
      (status === "any" ? post.status !== "trash" : post.status === status) &&
      (slug === null || post.slug === slug) &&
      (author === null || post.author === Number(author));
    const listed = this.posts.filter(isListed).toReversed();
    const size = Number(params.get("per_page") ?? 10);
    return { body: listed.slice(0, size).map((post) => this.#answer(post)) };
  }

  #create(user: WordPressUser, form: PostForm): Answer {
    if (!form.title && !form.content && !form.excerpt) {
      return refusal(400, "empty_content", "Content, title, and excerpt are empty.");
    }
    const post: WordPressPost = {
      id: 300 + this.posts.length,
      author: user.id,
      status: "draft",
      slug: "",
      title: "",
      content: "",
      excerpt: "",
      categories: [],
      tags: [],
      featured_media: 0,
    };
    this.#change(post, form);
    this.posts.push(post);
    return { status: 201, body: this.#answer(post) };
  }

  #update(post: WordPressPost, form: PostForm): Answer {
    const trouble = form.status === "publish" ? this.takeTrouble() : undefined;
    if (trouble === "limit") {
      // A firewall says that, and not WordPress.
      return { status: 429, headers: { "Retry-After": "600" }, body: "<html>Slow down</html>" };
    }
    if (trouble === "crash") {
      return { status: 503, body: "<html>Down for maintenance</html>" };
    }
    if (trouble === "refuse") {
      return refusal(403, "rest_cannot_publish", "Sorry, you are not allowed to publish this.");
    }
    this.#change(post, form);
    this.loseAnswer(trouble);
    return { body: this.#answer(post) };
  }

  /** Changes what is in the form. What the site does not have is left out without a word. */
  #change(post: WordPressPost, form: PostForm) {
    Object.assign(post, form);
    post.title = withoutTags(post.title);
    post.excerpt = withoutTags(post.excerpt);
    post.categories = post.categories.filter((id) => this.categories.has(id));
    post.tags = post.tags.filter((id) => this.tags.has(id));
    const isCover = ({ id, mime }: WordPressFile) =>
      id === post.featured_media && mime.startsWith("image/");
    post.featured_media = this.files.find(isCover)?.id ?? 0;
    if (post.status === "publish") {
      post.publishedAt ??= new Date();
      post.slug ||= post.title.toLowerCase().replaceAll(/[^a-z0-9]+/g, "-");
      if (post.categories.length === 0) {
        post.categories = [DEFAULT_CATEGORY];
      }
    }
  }

  #withPost(id: number, answer: (post: WordPressPost) => Answer): Answer {
    const post = this.posts.find((post) => post.id === id);
    return post ? answer(post) : refusal(404, "rest_post_invalid_id", "Invalid post ID.");
  }

  #answer({ title, content, excerpt, publishedAt, ...post }: WordPressPost) {
    return {
      ...post,
      // In UTC, but it does not say so.
      date_gmt: (publishedAt ?? new Date()).toISOString().slice(0, 19),
      link: publishedAt
        ? `https://blog.example/${post.slug}/`
        : `https://blog.example/?p=${post.id}`,
      title: { raw: title, rendered: title },
      content: { raw: content, rendered: content },
      excerpt: { raw: excerpt, rendered: excerpt },
    };
  }
}

/** WordPress reads titles, excerpts and the names of tags as HTML, and takes `<T>` for a tag. */
const withoutTags = (text: string) => text.replaceAll(/<[^>]*>?/g, "");

function describeUser({ id, username, canPublish }: WordPressUser) {
  const capabilities = {
    edit_posts: true,
    ...(canPublish && { publish_posts: true, upload_files: true }),
  };
  return { id, username, capabilities };
}

function refusal(status: number, code: string, message: string): Answer {
  return { status, body: { code, message, data: { status } } };
}
