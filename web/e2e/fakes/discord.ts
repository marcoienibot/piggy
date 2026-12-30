import { type Answer, Fake, type Request } from "./server.ts";

export interface DiscordChannel {
  id: string;
  server: string;
  name: string;
  /** 0 is a text channel, 4 a category, 5 an announcement channel and 15 a forum. */
  type: number;
  /** The category that it is in. */
  parent_id?: string;
  /** Whether the bot can see it, write there and read what others wrote. */
  isOpen: boolean;
}

export interface DiscordMessage {
  /** Has the time in it. */
  id: string;
  channel: string;
  text: string;
  reply_to: string | null;
  flags: number;
  files: { name: string; mime: string; description: string; content: Buffer }[];
}

/** What a message has, except its files. */
interface Params {
  content?: string;
  nonce?: string;
  enforce_nonce?: boolean;
  flags?: number;
  message_reference?: { message_id: string };
  attachments?: { id: number; filename: string; description?: string }[];
}

/**
 * The API for bots, as its docs describe it: https://docs.discord.com/developers/reference. The numbers of the errors are
 * from https://docs.discord.com/developers/topics/opcodes-and-status-codes#json.
 */
export class FakeDiscord extends Fake {
  bot = { id: "900", username: "Acme Piggy", bot: true };
  tokens = new Set<string>();
  servers: { id: string; name: string }[] = [];
  channels: DiscordChannel[] = [];
  /** The oldest one comes first. */
  messages: DiscordMessage[] = [];
  /** The messages of the last minutes by their nonces. */
  readonly #nonces = new Map<string, DiscordMessage>();

  protected async handle(request: Request): Promise<Answer> {
    const { method, url, headers } = request;
    if (!this.tokens.has(String(headers.authorization).replace(/^Bot /, ""))) {
      return refusal(401, 0, "401: Unauthorized");
    }
    const [place, id = "", part, ...rest] = url.pathname.replace("/api/v10/", "").split("/");
    const name = `${method} ${place}/${id}${part ? `/${part}` : ""}`;
    if (name === "GET users/@me") {
      return { body: this.bot };
    }
    if (name === "GET applications/@me") {
      return { body: { id: "800", name: this.bot.username } };
    }
    if (name === "GET users/@me/guilds") {
      return { body: this.servers };
    }
    if (place === "guilds") {
      const server = this.servers.find((one) => one.id === id);
      if (!server) {
        return refusal(404, 10004, "Unknown Guild");
      }
      const channels = this.channels.filter((one) => one.server === id && one.isOpen);
      return { body: part ? channels.map(shownChannel) : server };
    }
    const channel = this.channels.find((one) => place === "channels" && one.id === id);
    if (!channel) {
      return refusal(404, 10003, "Unknown Channel");
    }
    if (!channel.isOpen) {
      return refusal(403, 50001, "Missing Access");
    }
    switch (`${method} ${part ?? ""}`) {
      case "GET ":
        return { body: shownChannel(channel) };
      case "GET permissions":
        return { body: { permissions: RIGHTS } };
      case "GET messages":
        return rest.length > 0 ? this.#message(rest[0]) : this.#list(channel, url.searchParams);
      case "POST messages":
        return this.#send(channel, request);
      default:
        return refusal(404, 0, "404: Not Found");
    }
  }

  #message(id?: string): Answer {
    const message = this.messages.find((one) => one.id === id);
    return message ? { body: this.#shown(message) } : refusal(404, 10008, "Unknown Message");
  }

  /** The newest one comes first. */
  #list(channel: DiscordChannel, query: URLSearchParams): Answer {
    const before = query.get("before");
    const messages = this.messages
      .filter((one) => one.channel === channel.id && (!before || BigInt(one.id) < BigInt(before)))
      .toReversed()
      .slice(0, Number(query.get("limit") ?? 50));
    return { body: messages.map((message) => this.#shown(message)) };
  }

  async #send(channel: DiscordChannel, { headers, body }: Request): Promise<Answer> {
    const type = String(headers["content-type"]);
    let params: Params;
    const files: File[] = [];
    if (type.startsWith("multipart/")) {
      const init = { headers: { "Content-Type": type } };
      const form = await new Response(new Uint8Array(body), init).formData();
      const payload = form.get("payload_json");
      params = JSON.parse(payload instanceof File ? await payload.text() : String(payload));
      for (const { id } of params.attachments ?? []) {
        const file = form.get(`files[${id}]`);
        if (file instanceof File) {
          files.push(file);
        }
      }
    } else {
      params = JSON.parse(body.toString());
    }
    const trouble = this.takeTrouble();
    if (trouble === "limit") {
      const error = { message: "You are being rate limited.", retry_after: 600, global: false };
      return { status: 429, body: error };
    }
    if (trouble === "crash") {
      return refusal(500, 0, "500: Internal Server Error");
    }
    if (trouble === "refuse") {
      return refusal(403, 50013, "Missing Permissions");
    }
    const problem = this.#problemWith(params, files);
    if (problem) {
      return problem;
    }
    // Discord does not publish the same twice, for a few minutes.
    const known = params.enforce_nonce ? this.#nonces.get(params.nonce ?? "") : undefined;
    if (known) {
      return { body: this.#shown(known) };
    }
    const message = {
      id: newId(this.messages.length),
      channel: channel.id,
      text: (params.content ?? "").trim(),
      reply_to: params.message_reference?.message_id ?? null,
      flags: params.flags ?? 0,
      files: await Promise.all(
        files.map(async (file, index) => ({
          name: params.attachments?.[index]?.filename ?? "",
          mime: file.type,
          description: params.attachments?.[index]?.description ?? "",
          content: Buffer.from(await file.arrayBuffer()),
        })),
      ),
    };
    this.messages.push(message);
    this.#nonces.set(params.nonce ?? "", message);
    this.loseAnswer(trouble);
    return { body: this.#shown(message) };
  }

  /** The checks that Piggy should have done before. */
  #problemWith({ content = "", message_reference }: Params, files: File[]): Answer | null {
    if (!content.trim() && files.length === 0) {
      return refusal(400, 50006, "Cannot send an empty message");
    }
    if ([...content].length > 2000) {
      return invalid("content", "BASE_TYPE_MAX_LENGTH", "Must be 2000 or fewer in length.");
    }
    if (files.length > 10) {
      return refusal(400, 30015, "Maximum number of attachments in a message reached (10)");
    }
    const before = message_reference?.message_id;
    if (before && !this.messages.some(({ id }) => id === before)) {
      const code = "MESSAGE_REFERENCE_UNKNOWN_MESSAGE";
      return invalid("message_reference", code, "Unknown message");
    }
    return null;
  }

  #shown({ id, channel, text, reply_to, flags, files }: DiscordMessage) {
    return {
      id,
      channel_id: channel,
      author: this.bot,
      content: text,
      flags,
      type: reply_to ? 19 : 0,
      attachments: files.map(({ name, mime, description, content }, index) => ({
        id: String(index),
        filename: name,
        content_type: mime,
        description,
        size: content.length,
      })),
      ...(reply_to && {
        message_reference: { type: 0, message_id: reply_to, channel_id: channel },
      }),
    };
  }
}

/** To see a channel, write there with links and files, and read what is there. */
const RIGHTS = String((1 << 10) | (1 << 11) | (1 << 14) | (1 << 15) | (1 << 16));

const shownChannel = (channel: DiscordChannel, position = 0) => ({
  id: channel.id,
  guild_id: channel.server,
  name: channel.name,
  type: channel.type,
  parent_id: channel.parent_id ?? null,
  position,
});

/** https://docs.discord.com/developers/reference#snowflakes */
function newId(index: number) {
  return String((BigInt(Date.now() - 1_420_070_400_000) << 22n) + BigInt(index));
}

function refusal(status: number, code: number, message: string): Answer {
  return { status, body: { message, code } };
}

/** https://docs.discord.com/developers/reference#error-messages */
function invalid(field: string, code: string, message: string): Answer {
  const errors = { [field]: { _errors: [{ code, message }] } };
  return { status: 400, body: { message: "Invalid Form Body", code: 50035, errors } };
}
