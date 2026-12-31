import { type Answer, Fake, type Request } from "./server.ts";

export interface TelegramChat {
  id: number;
  type: "channel" | "supergroup" | "group" | "private";
  title: string;
  /** Only a public chat has one. */
  username?: string;
}

export interface TelegramMessage {
  /** Each chat counts for itself. */
  id: number;
  chat: number;
  text: string;
  reply_to: number | null;
  file: { mime: string; content: Buffer } | null;
  /** The messages of an album have the same one. */
  album: string | null;
}

/** What a request has besides the token: numbers and objects, or all of it as text if there are files. */
type Params = Record<string, unknown>;

/** The Bot API, as its docs describe it: https://core.telegram.org/bots/api. */
export class FakeTelegram extends Fake {
  bot = { id: 123456, is_bot: true, first_name: "Acme", username: "acme_bot" };
  tokens = new Set<string>();
  chats: TelegramChat[] = [];
  /** What the bot is there. It gets to know when that changes. */
  roles = new Map<number, "administrator" | "member" | "left">();
  /** The oldest one comes first. */
  messages: TelegramMessage[] = [];

  protected async handle({ url, headers, body }: Request): Promise<Answer> {
    const [, bot = "", method = ""] = url.pathname.split("/");
    if (!this.tokens.has(bot.replace("bot", ""))) {
      return refusal(401, "Unauthorized");
    }
    const type = String(headers["content-type"]);
    const files = new Map<string, File>();
    let params: Params;
    if (type.startsWith("multipart/")) {
      const init = { headers: { "Content-Type": type } };
      const form = [...(await new Response(new Uint8Array(body), init).formData())];
      params = Object.fromEntries(form.filter(([, value]) => typeof value === "string"));
      for (const [name, value] of form) {
        if (typeof value !== "string") {
          files.set(name, value);
        }
      }
    } else {
      params = JSON.parse(body.toString() || "{}");
    }
    switch (method) {
      case "getMe":
        return result(this.bot);
      case "getUpdates":
        return result(this.#updates());
      case "getChat":
        return this.#in(params, (chat) => result({ ...chat, permissions: EVERYTHING }));
      case "getChatMember":
        return this.#in(params, ({ id }) => result(this.#member(id)));
      case "getChatMemberCount":
        return this.#in(params, () => result(12));
      case "sendMessage":
      case "sendPhoto":
      case "sendVideo":
      case "sendMediaGroup":
        return this.#in(params, (chat) => this.#send(method, chat, params, files));
      default:
        return refusal(404, "Not Found");
    }
  }

  /** Runs `answer` for the chat that a request is about. */
  #in({ chat_id }: Params, answer: (chat: TelegramChat) => Answer | Promise<Answer>) {
    const isIt = ({ id, username }: TelegramChat) =>
      String(id) === String(chat_id) || (username && `@${username}` === chat_id);
    const chat = this.chats.find(isIt);
    return chat ? answer(chat) : refusal(400, "Bad Request: chat not found");
  }

  #member(chat: number) {
    const status = this.roles.get(chat) ?? "left";
    const rights = status === "administrator" && { can_post_messages: true };
    return { user: this.bot, status, ...rights };
  }

  /** Telegram keeps them for 24 hours, and gives the oldest ones. */
  #updates() {
    return [...this.roles.keys()].slice(0, 100).map((id, index) => ({
      update_id: 1000 + index,
      my_chat_member: {
        chat: this.chats.find((chat) => chat.id === id),
        date: seconds(),
        old_chat_member: { user: this.bot, status: "left" },
        new_chat_member: this.#member(id),
      },
    }));
  }

  async #send(method: string, chat: TelegramChat, params: Params, files: Map<string, File>) {
    const trouble = this.takeTrouble();
    if (trouble === "limit") {
      return tooManyRequests(600);
    }
    if (trouble === "crash") {
      return refusal(500, "Internal Server Error");
    }
    if (trouble === "refuse") {
      return refusal(400, "Bad Request: not enough rights to send text messages to the chat");
    }
    const role = this.roles.get(chat.id) ?? "left";
    if (role === "left") {
      return refusal(403, `Forbidden: bot is not a member of the ${chat.type} chat`);
    }
    const isAlbum = method === "sendMediaGroup";
    const items = isAlbum ? albumOf(params, files) : [itemOf(method, params, files)];
    const reply = asObject(params.reply_parameters)?.message_id;
    const problem = this.#problemWith(method, chat, items, reply);
    if (problem) {
      return refusal(400, `Bad Request: ${problem}`);
    }
    const album = isAlbum ? `album-${this.messages.length}` : null;
    const sent: TelegramMessage[] = [];
    for (const { text, file } of items) {
      const content = file && Buffer.from(await file.arrayBuffer());
      const message = {
        id: this.messages.filter((message) => message.chat === chat.id).length + 1,
        chat: chat.id,
        text,
        reply_to: typeof reply === "number" ? reply : null,
        file: file && content && { mime: file.type, content },
        album,
      };
      sent.push(message);
      this.messages.push(message);
    }
    this.loseAnswer(trouble);
    const shown = sent.map(({ id }) => ({ message_id: id, date: seconds(), chat }));
    return result(isAlbum ? shown : shown[0]);
  }

  /** The checks that Piggy should have done before. */
  #problemWith(method: string, chat: TelegramChat, items: Item[], reply: unknown) {
    const isText = method === "sendMessage";
    if (isText && !items[0]?.text) {
      return "message text is empty";
    }
    if (items.some(({ text }) => [...text].length > (isText ? 4096 : 1024))) {
      return isText ? "message is too long" : "message caption is too long";
    }
    if (!isText && items.some(({ file }) => !file)) {
      return "there is no photo in the request";
    }
    if (method === "sendMediaGroup" && (items.length < 2 || items.length > 10)) {
      return "wrong number of messages in the album";
    }
    const isThere = this.messages.some((one) => one.id === reply && one.chat === chat.id);
    return reply !== undefined && !isThere ? "message to be replied not found" : null;
  }
}

interface Item {
  text: string;
  file: File | null;
}

function itemOf(method: string, params: Params, files: Map<string, File>): Item {
  if (method === "sendMessage") {
    return { text: String(params.text ?? ""), file: null };
  }
  const file = files.get(method === "sendPhoto" ? "photo" : "video") ?? null;
  return { text: String(params.caption ?? ""), file };
}

function albumOf({ media }: Params, files: Map<string, File>): Item[] {
  const items: { media: string; caption?: string }[] = JSON.parse(String(media));
  return items.map(({ media, caption = "" }) => ({
    text: caption,
    file: files.get(media.replace("attach://", "")) ?? null,
  }));
}

/** In a form, objects are JSON. */
function asObject(value: unknown): Params | undefined {
  return typeof value === "string" ? JSON.parse(value) : (value as Params | undefined);
}

/** What the members of a group can do. */
const EVERYTHING = { can_send_messages: true, can_send_photos: true, can_send_videos: true };

const seconds = () => Math.floor(Date.now() / 1000);

const result = (result: unknown): Answer => ({ body: { ok: true, result } });

function refusal(error_code: number, description: string): Answer {
  return { status: error_code, body: { ok: false, error_code, description } };
}

function tooManyRequests(retry_after: number): Answer {
  const description = `Too Many Requests: retry after ${retry_after}`;
  const body = { ok: false, error_code: 429, description, parameters: { retry_after } };
  return { status: 429, body };
}
