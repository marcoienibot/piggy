import { type Chat, findChats, findDiscordChannels } from "./api";
import type { Choice } from "./Choices";
import type { Login, Values } from "./LoginForm";

/** A network that Piggy publishes to by itself, and what it needs for that. */
export interface Network extends Login {
  /** As in the catalog. */
  id: string;
  name: string;
  /** What the user pastes, for sentences. */
  secret: string;
}

/** In the order in which the user can choose them. */
export const NETWORKS: [Network, ...Network[]] = [
  {
    id: "mastodon",
    name: "Mastodon",
    secret: "token",
    fields: [
      {
        name: "server",
        label: "Address of your server",
        kind: "address",
        placeholder: "https://mastodon.social",
      },
      { name: "token", label: "Access token", kind: "secret" },
    ],
    Steps: MastodonSteps,
  },
  {
    id: "bluesky",
    name: "Bluesky",
    secret: "app password",
    fields: [
      { name: "handle", label: "Handle", kind: "text", placeholder: "name.bsky.social" },
      { name: "password", label: "App password", kind: "secret" },
    ],
    Steps: BlueskySteps,
  },
  {
    id: "telegram",
    name: "Telegram",
    secret: "token",
    fields: [
      { name: "token", label: "Token of the bot", kind: "secret" },
      {
        name: "chat",
        label: "Channel or group",
        kind: "text",
        placeholder: "@acmenews",
        search: {
          label: "Find it",
          nothing:
            "Telegram says nothing about a channel or group of this bot. Write something in the channel, or add the bot to it again, and then look again.",
          more: "Telegram only tells about the first 100 things that happened, so a new channel or group can be missing. Then enter the link to one of its posts instead.",
          find: async ({ token = "" }) => {
            const { chats, is_all } = await findChats(token);
            return { choices: chats.map((chat) => toChoice(chat, chats)), isAll: is_all };
          },
        },
      },
    ],
    Steps: TelegramSteps,
  },
  {
    id: "discord",
    name: "Discord",
    secret: "token",
    fields: [
      { name: "token", label: "Token of the bot", kind: "secret" },
      {
        name: "link",
        label: "Link to the channel",
        kind: "text",
        placeholder: "https://discord.com/channels/123/456",
        search: {
          label: "Find it",
          nothing:
            "The bot cannot see a channel yet. Add it to your server, and then look again. A private channel has to let the bot in, too.",
          more: "Piggy only looked at the first 20 servers of the bot, so a channel can be missing. Then enter the link to it instead.",
          find: async ({ token = "" }) => {
            const { channels, is_all, invitation } = await findDiscordChannels(token);
            return {
              choices: channels.map(({ link, name, server }) => {
                return { value: link, name, detail: server };
              }),
              isAll: is_all,
              link: { label: "Add the bot to a server", address: invitation },
            };
          },
        },
      },
    ],
    Steps: DiscordSteps,
  },
  {
    id: "devto",
    name: "Dev.to",
    secret: "API key",
    fields: [{ name: "key", label: "API key", kind: "secret" }],
    Steps: DevtoSteps,
  },
  {
    id: "wordpress",
    name: "WordPress",
    secret: "application password",
    fields: [
      {
        name: "server",
        label: "Address of your site",
        kind: "address",
        placeholder: "https://blog.example.com",
      },
      { name: "username", label: "Username", kind: "text" },
      { name: "password", label: "Application password", kind: "secret" },
    ],
    Steps: WordPressSteps,
  },
];

function toChoice({ chat, name, handle, is_channel }: Chat, chats: Chat[]): Choice {
  const kind = is_channel ? "channel" : "group";
  const isTwin = chats.some((other) => other.chat !== chat && other.name === name);
  const privately = isTwin ? `private ${kind} ${chat}` : `private ${kind}`;
  return { value: chat, name, detail: handle ? `${kind} @${handle}` : privately };
}

function MastodonSteps({ values }: { values: Values }) {
  // The server also takes a handle, such as "@acme@mastodon.social".
  const server = (values.server ?? "").trim().replace(/^[^/]*@/, "");
  const page = pageOf(server, "/settings/applications/new");
  return (
    <ol className="steps">
      <li>
        On your server, open Preferences, then Development, then New application.{" "}
        {page && (
          <a href={page} target="_blank" rel="noreferrer">
            Open that page
          </a>
        )}
      </li>
      <li>
        Enter a name such as “Piggy”, which Mastodon shows below your posts. Leave the redirect URI
        as it is.
      </li>
      <li>
        Under Scopes, choose only <code>profile</code>, <code>read:statuses</code>,{" "}
        <code>write:statuses</code> and <code>write:media</code>. An old server has{" "}
        <code>read:accounts</code> instead of <code>profile</code>.
      </li>
      <li>Submit it, open the new application, and copy “Your access token”.</li>
    </ol>
  );
}

function BlueskySteps() {
  return (
    <ol className="steps">
      <li>
        In Bluesky, open Settings, then Privacy and security, then App passwords.{" "}
        <a href="https://bsky.app/settings/app-passwords" target="_blank" rel="noreferrer">
          Open that page
        </a>
      </li>
      <li>
        Choose Add App Password, and enter a name such as “Piggy”. Leave the access to your direct
        messages off.
      </li>
      <li>
        Copy the app password, which Bluesky shows only once. Never enter the password of your
        account here.
      </li>
    </ol>
  );
}

function TelegramSteps() {
  return (
    <ol className="steps">
      <li>
        In Telegram, open{" "}
        <a href="https://t.me/BotFather" target="_blank" rel="noreferrer">
          @BotFather
        </a>{" "}
        and send <code>/newbot</code>. Choose a name, which people see in groups, and a user name
        that ends in “bot”. BotFather answers with the token.
      </li>
      <li>
        For a channel: open its settings, then Administrators, and add the bot. It only needs the
        right to post messages.
      </li>
      <li>For a group: add the bot like a person. It does not have to be an administrator.</li>
      <li>
        Enter the @username of the channel or group, or the link to one of its posts. Or use “Find
        it”, also for a private one. That works for a day after you added the bot.
      </li>
    </ol>
  );
}

function DiscordSteps() {
  return (
    <ol className="steps">
      <li>
        On Discord,{" "}
        <a
          href="https://discord.com/developers/applications?new_application=true"
          target="_blank"
          rel="noreferrer"
        >
          make a new application
        </a>
        . People see its name above your posts.
      </li>
      <li>Open its page “Bot”, choose “Reset Token”, and copy the token.</li>
      <li>
        Enter the token here, and choose “Find it”. Below that you get a link to add the bot to your
        server, with only the permissions that it needs.
      </li>
      <li>
        Look again after that, and choose the channel. For a private channel, first add the bot in
        its settings, under Permissions.
      </li>
    </ol>
  );
}

function DevtoSteps() {
  return (
    <ol className="steps">
      <li>
        On Dev.to, open Settings, then Extensions, and go to DEV Community API Keys.{" "}
        <a href="https://dev.to/settings/extensions" target="_blank" rel="noreferrer">
          Open that page
        </a>
      </li>
      <li>Enter a description such as “Piggy”, and choose Generate API Key.</li>
      <li>Open the new key in the list, and copy it.</li>
    </ol>
  );
}

function WordPressSteps({ values }: { values: Values }) {
  // The site can be in a directory, and people copy the address of any page.
  const site = (values.server ?? "").trim().replace(/\/wp-(admin|login|json)\b.*$|[?#].*$/, "");
  const page = pageOf(site.replace(/\/*$/, "/"), "wp-admin/profile.php");
  return (
    <ol className="steps">
      <li>
        Log in to your site as a user who can publish posts. Open Users, then Profile, and go down
        to Application Passwords. On WordPress.com, only sites with a paid plan have them.{" "}
        {page && (
          <a href={`${page}#application-passwords-section`} target="_blank" rel="noreferrer">
            Open that page
          </a>
        )}
      </li>
      <li>Enter a name such as “Piggy”, and choose Add Application Password.</li>
      <li>Copy the password that appears. The one that you log in with does not work here.</li>
    </ol>
  );
}

/** A page of the server that the user is entering, as soon as that looks like an address. */
function pageOf(server: string, path: string): string | null {
  const text = server.trim();
  const address = text.includes("://") ? text : `https://${text}`;
  const url = URL.canParse(address) ? new URL(path, address) : null;
  return url?.protocol === "https:" && url.hostname.includes(".") ? url.href : null;
}
