import { createHash, randomUUID } from "node:crypto";
import { type Answer, Fake, type Request } from "./server.ts";

export interface BlueskyAccount {
  did: string;
  handle: string;
  displayName: string;
  appPasswords: string[];
}

interface Session {
  did: string;
  access: string;
  refresh: string;
  /** A real one works for some hours. */
  isExpired: boolean;
}

/** Such as a post. `$link` stands for the hash of something. */
type Json = null | boolean | number | string | Json[] | { [key: string]: Json };
type JsonObject = { [key: string]: Json };

export interface BlueskyPost {
  uri: string;
  record: JsonObject & { text: string };
}

interface BlueskyFile {
  mime: string;
  content: Buffer;
}

interface Write {
  $type: string;
  collection: string;
  rkey: string;
  /** Missing if the record goes away. */
  value?: JsonObject;
}

interface Embed {
  $type: string;
  images?: EmbeddedFile[];
  items?: EmbeddedFile[];
  video?: Blob;
}

interface EmbeddedFile {
  image: Blob;
  alt: string;
}

interface Blob {
  ref: { $link: string };
  mimeType: string;
  size: number;
}

interface Reference {
  uri: string;
  cid: string;
}

const POST = "app.bsky.feed.post";
const THREADGATE = "app.bsky.feed.threadgate";
/** https://atproto.com/specs/tid */
const TID = /^[2-7a-j][2-7a-z]{12}$/;

/**
 * Bluesky, as its docs describe it: https://atproto.com/specs/xrpc. The app, the directory of accounts, the server that has their
 * posts and the video service are all at the same address here.
 */
export class FakeBluesky extends Fake {
  accounts: BlueskyAccount[] = [];
  /** By their addresses. */
  readonly records = new Map<string, JsonObject>();
  /** By their hashes. */
  readonly files = new Map<string, BlueskyFile>();
  #sessions: Session[] = [];
  readonly #videos = new Map<string, { did: string; content: Buffer; isAsked: boolean }>();

  /** What an account published, the oldest one first. */
  posts(did: string): BlueskyPost[] {
    const posts = [...this.records].filter(([uri]) => uri.startsWith(`at://${did}/${POST}/`));
    // The keys are times.
    return posts
      .sort(([a], [b]) => (a < b ? -1 : 1))
      .map(([uri, record]) => ({
        uri,
        record: record as BlueskyPost["record"],
      }));
  }

  /** Every access token is too old from now on. */
  expire() {
    for (const session of this.#sessions) {
      session.isExpired = true;
    }
  }

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers, body } = request;
    const token = headers.authorization?.replace("Bearer ", "");
    const { searchParams: params, pathname } = url;
    if (pathname.startsWith("/did:")) {
      return this.#document(pathname.slice(1));
    }
    switch (`${method} ${pathname.replace("/xrpc/", "")}`) {
      case "GET com.atproto.identity.resolveHandle": {
        const did = this.#account(params.get("handle"))?.did;
        return did ? { body: { did } } : refusal(400, "InvalidRequest", "Unable to resolve handle");
      }
      case "POST com.atproto.server.createSession":
        return this.#logIn(JSON.parse(body.toString()));
      case "POST com.atproto.server.refreshSession":
        return this.#refresh(token);
      case "GET com.atproto.repo.getRecord": {
        const [repo, collection, rkey] = ["repo", "collection", "rkey"].map((it) => params.get(it));
        const uri = `at://${repo}/${collection}/${rkey}`;
        const value = this.records.get(uri);
        return value
          ? { body: { uri, cid: cidOf(value), value } }
          : refusal(400, "RecordNotFound", `Could not locate record: ${uri}`);
      }
      case "POST app.bsky.video.uploadVideo":
        return this.#uploadVideo(token, params.get("did"), body);
      case "GET app.bsky.video.getJobStatus":
        return this.#videoStatus(params.get("jobId") ?? "");
    }
    const session = this.#sessions.find(({ access }) => access === token);
    if (!token) {
      return refusal(401, "AuthMissing", "Authentication Required");
    }
    // It is not 401, as one could think.
    if (!session || session.isExpired) {
      return refusal(400, "ExpiredToken", "Token has expired");
    }
    const { did } = session;
    switch (`${method} ${pathname.replace("/xrpc/", "")}`) {
      case "GET com.atproto.server.getSession":
        return { body: { did, handle: this.#account(did)?.handle, active: true } };
      case "GET com.atproto.server.getServiceAuth": {
        const isRight =
          params.get("aud") === `did:web:127.0.0.1%3A${new URL(this.url).port}` &&
          params.get("lxm") === "com.atproto.repo.uploadBlob" &&
          Number(params.get("exp")) <= Date.now() / 1000 + 3600;
        return isRight
          ? { body: { token: `video ${did}` } }
          : refusal(400, "BadExpiration", "This is not what the video service needs");
      }
      case "POST com.atproto.repo.uploadBlob":
        return { body: { blob: this.#store(String(headers["content-type"]), body) } };
      case "POST com.atproto.repo.applyWrites":
        return this.#write(did, JSON.parse(body.toString()));
      default:
        return refusal(501, "MethodNotImplemented", "Method Not Implemented");
    }
  }

  #account(name: string | null) {
    return this.accounts.find(({ did, handle }) => did === name || handle === name);
  }

  #document(did: string): Answer {
    const account = this.#account(did);
    if (!account) {
      return refusal(404, "NotFound", `DID not registered: ${did}`);
    }
    const type = "AtprotoPersonalDataServer";
    const service = [{ id: "#atproto_pds", type, serviceEndpoint: this.url }];
    return { body: { id: did, alsoKnownAs: [`at://${account.handle}`], service } };
  }

  #logIn({ identifier, password }: { identifier: string; password: string }): Answer {
    const account = this.#account(identifier);
    return account?.appPasswords.includes(password)
      ? this.#newSession(account.did)
      : refusal(401, "AuthenticationRequired", "Invalid identifier or password");
  }

  /** Each token gets the next session only once. */
  #refresh(token: string | undefined): Answer {
    const session = this.#sessions.find(({ refresh }) => refresh === token);
    if (!session) {
      return refusal(400, "ExpiredToken", "Token has been revoked");
    }
    this.#sessions = this.#sessions.filter((one) => one !== session);
    return this.#newSession(session.did);
  }

  #newSession(did: string): Answer {
    const session = { did, access: randomUUID(), refresh: randomUUID(), isExpired: false };
    this.#sessions.push(session);
    const { access: accessJwt, refresh: refreshJwt } = session;
    return { body: { did, handle: this.#account(did)?.handle, accessJwt, refreshJwt } };
  }

  #store(mime: string, content: Buffer) {
    const cid = toCid(0x55, content);
    this.files.set(cid, { mime, content });
    return { $type: "blob", ref: { $link: cid }, mimeType: mime, size: content.length };
  }

  #uploadVideo(token: string | undefined, did: string | null, content: Buffer): Answer {
    if (!did || token !== `video ${did}`) {
      return refusal(401, "AuthRequired", "This token is not for this service");
    }
    const jobId = randomUUID();
    this.#videos.set(jobId, { did, content, isAsked: false });
    return { body: { jobId, did, state: "JOB_STATE_CREATED" } };
  }

  /** Converting a video takes until somebody has asked for it once. */
  #videoStatus(jobId: string): Answer {
    const video = this.#videos.get(jobId);
    if (!video) {
      return refusal(400, "InvalidRequest", "Job not found");
    }
    const { did, content, isAsked } = video;
    video.isAsked = true;
    const state = isAsked ? "JOB_STATE_COMPLETED" : "JOB_STATE_ENCODING";
    const blob = isAsked ? this.#store("video/mp4", content) : undefined;
    return { body: { jobStatus: { jobId, did, state, blob } } };
  }

  /** Everything is written, or nothing. */
  #write(did: string, form: { repo: string; writes: Write[] }): Answer {
    const trouble = this.takeTrouble();
    if (trouble === "limit") {
      return tooManyRequests();
    }
    if (trouble === "crash") {
      return refusal(500, "InternalServerError", "Internal Server Error");
    }
    if (trouble === "refuse") {
      return refusal(400, "InvalidRequest", "Text is not what this server wants to have");
    }
    const { repo, writes } = form;
    const added = new Map<string, JsonObject>();
    const deleted = new Set<string>();
    // Creates what is not there, and changes or deletes what is.
    let fits = true;
    for (const { $type, collection, rkey, value } of writes) {
      const uri = `at://${did}/${collection}/${rkey}`;
      const action = $type.replace("com.atproto.repo.applyWrites#", "");
      fits &&= this.records.has(uri) === (action !== "create");
      if (!value && action === "delete" && repo === did) {
        deleted.add(uri);
        continue;
      }
      const problem =
        repo !== did || !value || !["create", "update"].includes(action)
          ? "Invalid write"
          : !TID.test(rkey)
            ? "Invalid record key"
            : value.$type !== collection || !isTime(value.createdAt)
              ? "Invalid record"
              : collection === POST
                ? this.#problemWith(value, added)
                : gateProblem(collection, value, `at://${did}/${POST}/${rkey}`);
      if (problem) {
        return refusal(400, "InvalidRequest", `Invalid ${collection} record: ${problem}`);
      }
      added.set(uri, value as JsonObject);
    }
    if (!fits) {
      return refusal(500, "InternalServerError", "Internal Server Error");
    }
    for (const [uri, value] of added) {
      this.records.set(uri, value);
    }
    for (const uri of deleted) {
      this.records.delete(uri);
    }
    this.loseAnswer(trouble);
    const results = writes.map(({ $type, collection, rkey, value }) => ({
      $type: `${$type}Result`,
      // What is deleted has no address.
      ...(value && {
        uri: `at://${did}/${collection}/${rkey}`,
        cid: cidOf(value),
        validationStatus: "valid",
      }),
    }));
    return { body: { commit: { cid: cidOf({}), rev: "3n5v4mr462222" }, results } };
  }

  /**
   * The checks that Piggy should have done before. `added` has the posts before this one. A real server does not look at
   * the links between posts, but its app does not show a thread with wrong ones.
   */
  #problemWith(post: JsonObject, added: Map<string, JsonObject>): string | null {
    const text = String(post.text);
    const bytes = Buffer.from(text);
    if ([...new Intl.Segmenter().segment(text)].length > 300 || bytes.length > 3000) {
      return "text must not be longer than 300 graphemes";
    }
    const {
      facets = [],
      reply,
      embed,
    } = post as unknown as {
      facets?: { index: { byteStart: number; byteEnd: number }; features: { $type: string }[] }[];
      reply?: { root: Reference; parent: Reference };
      embed?: Embed;
    };
    const isPart = ({ index: { byteStart, byteEnd } }: (typeof facets)[number]) => {
      const part = bytes.subarray(byteStart, byteEnd).toString();
      return byteStart < byteEnd && byteEnd <= bytes.length && !part.includes("\uFFFD");
    };
    if (!facets.every((facet) => isPart(facet) && facet.features.length > 0)) {
      return "a facet is not a part of the text";
    }
    for (const { uri, cid } of reply ? [reply.root, reply.parent] : []) {
      const target = added.get(uri) ?? this.records.get(uri);
      if (!target || cidOf(target) !== cid) {
        return "the post that this one answers is not there";
      }
    }
    if (!embed) {
      return text ? null : "there is nothing in it";
    }
    return this.#embedProblem(embed);
  }

  #embedProblem({ $type, images, items, video }: Embed): string | null {
    const [files, max, maxSize] =
      $type === "app.bsky.embed.images"
        ? [images?.map(({ image }) => image), 4, 2_000_000]
        : $type === "app.bsky.embed.gallery"
          ? [items?.map(({ image }) => image), 10, 2_000_000]
          : [video && [video], 1, 300_000_000];
    if (!files?.length || files.length > max) {
      return "wrong number of files";
    }
    const isRight = ({ ref, mimeType, size }: Blob) => {
      const file = this.files.get(ref.$link);
      return file?.mime === mimeType && file.content.length === size && size <= maxSize;
    };
    return files.every(isRight) ? null : "Could not find blob";
  }
}

function gateProblem(collection: string, { post, allow }: JsonObject, expected: string) {
  const isGate = collection === THREADGATE && post === expected && Array.isArray(allow);
  return isGate ? null : "this is not the gate of the first post";
}

const isTime = (value: Json | undefined) =>
  typeof value === "string" && !Number.isNaN(Date.parse(value));

/** The hash of a record: https://atproto.com/specs/data-model */
function cidOf(record: Json) {
  return toCid(0x71, encode(record));
}

function toCid(codec: number, content: Uint8Array) {
  const hash = createHash("sha256").update(content).digest();
  return `b${toBase32(Buffer.concat([Buffer.from([1, codec, 0x12, hash.length]), hash]))}`;
}

const LETTERS = "abcdefghijklmnopqrstuvwxyz234567";

function toBase32(bytes: Buffer) {
  const bits = [...bytes].map((byte) => byte.toString(2).padStart(8, "0")).join("");
  const parts = bits.match(/.{1,5}/g) ?? [];
  return parts.map((part) => LETTERS[Number.parseInt(part.padEnd(5, "0"), 2)]).join("");
}

function fromBase32(text: string) {
  const bits = [...text].map((letter) => LETTERS.indexOf(letter).toString(2).padStart(5, "0"));
  const bytes = bits.join("").match(/.{8}/g) ?? [];
  return Buffer.from(bytes.map((byte) => Number.parseInt(byte, 2)));
}

/** CBOR with the only order and the shortest numbers: https://ipld.io/specs/codecs/dag-cbor/spec/ */
function encode(value: Json): Buffer {
  if (typeof value === "string") {
    const bytes = Buffer.from(value);
    return Buffer.concat([head(3, bytes.length), bytes]);
  }
  if (typeof value === "number") {
    return head(0, value);
  }
  if (Array.isArray(value)) {
    return Buffer.concat([head(4, value.length), ...value.map(encode)]);
  }
  if (value === null || typeof value === "boolean") {
    return Buffer.from([value === null ? 0xf6 : value ? 0xf5 : 0xf4]);
  }
  if (typeof value.$link === "string") {
    const cid = fromBase32(value.$link.slice(1));
    return Buffer.concat([head(6, 42), head(2, cid.length + 1), Buffer.from([0]), cid]);
  }
  const fields = Object.entries(value)
    .map(([name, value]) => [Buffer.from(name), encode(value)] as const)
    .sort(([a], [b]) => a.length - b.length || Buffer.compare(a, b));
  const parts = fields.flatMap(([name, value]) => [head(3, name.length), name, value]);
  return Buffer.concat([head(5, fields.length), ...parts]);
}

function head(kind: number, number: number) {
  const start = kind << 5;
  if (number < 24) {
    return Buffer.from([start | number]);
  }
  const size = number < 2 ** 8 ? 1 : number < 2 ** 16 ? 2 : 4;
  const bytes = Buffer.alloc(size + 1);
  bytes[0] = start | { 1: 24, 2: 25, 4: 26 }[size];
  bytes.writeUIntBE(number, 1, size);
  return bytes;
}

/** https://atproto.com/specs/xrpc#error-responses */
function refusal(status: number, error: string, message: string): Answer {
  return { status, body: { error, message } };
}

/** https://bsky.network/docs/rate-limits */
function tooManyRequests(): Answer {
  const headers = {
    "RateLimit-Limit": "5000",
    "RateLimit-Remaining": "0",
    "RateLimit-Reset": String(Math.ceil(Date.now() / 1000) + 600),
    "RateLimit-Policy": "5000;w=3600",
    "Retry-After": "600",
  };
  return { ...refusal(429, "RateLimitExceeded", "Rate Limit Exceeded"), headers };
}
