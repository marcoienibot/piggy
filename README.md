<img src="assets/icon.svg" width="64" height="64" alt="">

# Piggy

Piggy is a self-hosted web app for writing a post once and publishing it to many social networks. It
publishes to Mastodon, Bluesky, Telegram, Discord, Dev.to and WordPress by itself. For others, such as X, LinkedIn and
Instagram, you can connect [Buffer](https://buffer.com) or [Postiz](https://postiz.com), or publish there by hand with
what Piggy gets ready. Piggy is made for one person, runs as a single small binary, and installs on your phone and your
computer.

What it does so far:

- **Write** drafts with threads, images and videos on all your devices, also offline, and search all your posts. One
  button splits a long text into a thread, and another one copies a post to a new draft. Other apps can
  [share to Piggy](#share-to-piggy).
- **Let an AI help**: buttons such as “Fix grammar” and “Shorten to fit” suggest edits that you accept or
  reject one by one, and images get alt texts. This uses your own Claude or ChatGPT plan.
- **Choose channels**, or the same as last time, and see for each one how much room is left, what does not fit and what
  is missing. A channel can have a text and settings of its own. With groups, you switch between your accounts and
  those of a page.
- **Tag people** with one name for all networks. An [address book](#tag-people) knows their handle on each of them.
- **Publish** now, later or at your next free posting time, to your own accounts without any other service. There, a
  scheduled post moves to another time, or goes out now, in one step. Piggy shows what goes out on each day, which
  posting times are free, and what became of a post on every channel. It does not send a post again when an answer gets
  lost, and asks you before it starts to publish something more than 15 minutes late.
- **Publish by hand** on LinkedIn, X and Instagram, [without any service](#publish-by-hand). When it is time, one
  button opens the network, with the text or the files in the new post where that is possible.
- **Get a notification** when a post needs you or when it is time to publish it by hand, also while Piggy is closed. Each
  browser can turn that on in the settings, under “General”.
- **Use the keyboard**: `n` starts a new draft, `/` searches, and Ctrl+Enter (Cmd+Enter on a Mac) goes from the text
  of a draft to “Publish”, without publishing it, or to the channels if none is chosen. Ctrl+Shift+Enter adds a post
  below the one that you are in. `?` shows all shortcuts, like the icon in the menu, and lets you turn off the single
  keys.
- **Let AI agents write drafts**, such as Claude Code and Codex, through [MCP](docs/MCP.md). You edit and publish
  them: an agent cannot publish anything.

[docs/DEPLOY.md](docs/DEPLOY.md) explains how to run Piggy on a server, [docs/TERMS.md](docs/TERMS.md) what the terms of the
other services allow, and [the plan](docs/PLAN.md) how it is made.

## Build and run

You need stable [Rust](https://rustup.rs), [wasm-pack](https://github.com/wasm-bindgen/wasm-pack)
(`cargo install wasm-pack`) and [Node.js](https://nodejs.org) 24.15 or newer, on macOS or Linux.

```sh
wasm-pack build crates/rules --target web
(cd web && npm ci && npm run build)
cargo build --release
target/release/piggy
```

The web app is inside the binary, so `target/release/piggy` is the only file you need to deploy. Piggy
prints the address to open and a one-time setup code.

| Option | Environment variable | Default |
|---|---|---|
| `--listen` | `PIGGY_LISTEN` | `127.0.0.1:4747` |
| `--data-dir` | `PIGGY_DATA_DIR` | `~/.piggy` |
| `--public-url` | `PIGGY_PUBLIC_URL` | `http://localhost:<port>` |
| `--claude-path` | `PIGGY_CLAUDE_PATH` | searched in `PATH` and the usual places |
| `--codex-path` | `PIGGY_CODEX_PATH` | searched in `PATH` and the usual places |

The public URL is the address you open in the browser. To use Piggy from another device, put it behind
a reverse proxy with HTTPS and set the public URL to that address, see [docs/DEPLOY.md](docs/DEPLOY.md). `RUST_LOG` sets
the log level.

## Connect your accounts

Piggy publishes to these by itself. Add them under "Accounts" in the settings of Piggy:

- **Mastodon**: the address of your server, and an access token. You get one on your server under Preferences →
  Development → New application, with the scopes `profile`, `read:statuses`, `write:statuses` and `write:media`.
- **Bluesky**: your handle, and an [app password](https://bsky.app/settings/app-passwords). You get one under Settings →
  Privacy and security → App passwords. Piggy does not take the password of your account.
- **Telegram**: the token of a bot, which [@BotFather](https://t.me/BotFather) gives you for `/newbot`, and the channel or
  group. Make the bot an administrator of the channel who can post messages, or add it to the group. Telegram does not let
  a bot look for what it has published. So if an answer gets lost, Piggy asks you whether the post is there.
- **Discord**: the token of a bot, and the link to a channel of your server. Make a
  [new application](https://discord.com/developers/applications?new_application=true), and reset the token on its page
  “Bot”. With that, Piggy gives you the link that adds the bot to your server with only the permissions it needs, and then
  finds the channels. A private channel has to let the bot in first. Mentions such as @everyone notify nobody.
- **Dev.to**: an API key. You get one under [Settings → Extensions](https://dev.to/settings/extensions) → DEV Community
  API Keys.
- **WordPress**, for a site of your own with HTTPS: its address, your username, and an application password. You get one
  on your site under Users → Profile → Application Passwords. The password that you log in with does not work. The user
  has to be allowed to publish posts. On WordPress.com, only sites with a paid plan have application passwords.

On Dev.to and WordPress, a post becomes an article. It has a title, its text is Markdown, and the first image is the
cover.

Piggy keeps a post for later until its time, so it has to be running then.

**Buffer and Postiz are optional.** They are for the networks that Piggy cannot publish to by itself. Use one of them,
both, or none:

- **Buffer**: a key from its [API settings](https://publish.buffer.com/settings/api) with the permissions
  `account:read`, `posts:read`, `posts:write` and `assets:write`. For Instagram, TikTok and YouTube, Buffer
  can also send a reminder to your phone instead of publishing.
- **Postiz**: the address of your server, and the key from Settings → Developers there.

The tokens, app passwords and keys stay on your server, and no browser gets them back. When you add an account to Buffer or
Postiz, use “Refresh” in the settings to see it in Piggy.

You can add several accounts on the same network. A group keeps accounts together, such as your personal ones or those of a
page. When you switch to another group in a draft, the post and its settings move to the accounts of that group on the same
networks.

### Publish by hand

On LinkedIn, X and Instagram, you can also publish without a service, a token or an app. Under “By hand” in the settings,
choose the network, and enter a name that tells the channel from your others. You write, check and schedule a post for it as
for every other channel, also together with them.

Piggy never sends anything to such a channel. When the post is due, it is under “Time to post” on the page “Scheduled”, and
a notification says so if you have turned them on. Open it there, and its main button brings you as close to the finished
post as the network allows:

| | On a computer | On a phone |
| --- | --- | --- |
| X | A new post with the text | The same in the app. With files, the share sheet, where you choose X and paste the text. |
| LinkedIn | A new post with the text | The share sheet, where you choose LinkedIn. It gets the files, or the text if there are none. |
| Instagram | The website, where you paste the text | The share sheet, where you choose Instagram and paste the text |

The button also copies the text, because the networks can drop it. The page says what you still have to add there, such as
the other posts of a thread, and has everything to copy and to download. That is also the way if your browser has no share
sheet or does not let Piggy copy, for example without HTTPS. Then press “Mark as posted”, and add the link if you want to
find the post again. It waits as long as you need, also if Piggy was off when it was due.

## Share to Piggy

Install Piggy on an Android phone, and it is in the share menu for texts, links, images and videos: what you share becomes a
new draft, also offline. Anywhere else, for example in a shortcut on an iPhone, a link such as
`https://piggy.example/share?text=Hello&url=https://example.com` does that for text. With the address of your Piggy in it,
this bookmark does it for the page that you are on, with the words that you selected there:

```js
javascript:void open("https://piggy.example/share?"+new URLSearchParams({title:document.title,text:getSelection(),url:location}))
```

## Tag people

A handle in a text, such as `@alice`, goes out as you wrote it, and most networks make a tag out of it. But people have
another handle on every network, and none on some. For that, the settings of Piggy have an address book. For everybody in
it, you write what each network gets: their handle, or other words. Where you write nothing, it gets the name, which the
field shows in gray.

In a post, write `@` and choose somebody. `@{Alice Rossi}` then stands for them, and Piggy shows below the text what
becomes of it on each channel, and counts the characters of that. A post that is scheduled already keeps the handles that
it had. If nobody has the name, Piggy warns you, and the text goes out as it is.

The address book does not check handles. Only where Piggy publishes to Bluesky by itself, it looks them up, and one that
nobody has stays normal text. Piggy can only send text, so this is what a network makes of it:

| Network | |
|---|---|
| X, Instagram, Threads, TikTok | A handle such as `@alice` is a tag. |
| Mastodon | The handle needs the server, as in `@alice@mastodon.social`. Without it, it means somebody on your own server. |
| Bluesky | The handle has to be complete, as in `@alice.bsky.social`. |
| Discord | Where Piggy publishes by itself, `<@123456789012345678>` with the id of a user shows their name, but notifies nobody. |
| Telegram | A username such as `@alice` is a link to them. |
| Dev.to | A username such as `@alice` is a link to them, but not in code. |
| YouTube | It has tags for channels, but its help only says how to choose them in YouTube itself. So a handle may stay text. |
| LinkedIn, Facebook, Pinterest, Google Business Profile, WordPress | **No tags.** They show whatever you write as normal text, so a name is better than a handle. |

Titles, first comments, content warnings, excerpts and alt texts are not changed: `@{Alice Rossi}` stays there as it is.

## AI

Piggy uses the [Claude](https://code.claude.com/docs) or [Codex](https://developers.openai.com/codex/cli)
program on the server, with your own subscription. Install one of them, and sign in as the user that runs
Piggy:

```sh
claude auth login
codex login
```

The settings of Piggy then show the models you can use. Piggy does not touch your sign-in, never uses an
API key, and gives the AI no tools. The AI gets the post or the image, and what the programs themselves add:
Claude the email address of your account, and Codex your own `~/.codex/AGENTS.md`. If your plan has usage
credits turned on, a run can spend them once the limit of the plan is reached. You can turn them off in your
account.

## Develop

Build the platform rules once, and again after a change in `crates/rules`. Then start the server and the
web app in two terminals, and open <http://localhost:5173>:

```sh
wasm-pack build crates/rules --target web
cargo run -- --data-dir dev-data --public-url http://localhost:5173
cd web && npm ci && npm run dev
```

You need no account to try publishing. This starts a Mastodon, a Bluesky, a Telegram, a Discord, a Dev.to, a site with
WordPress, a Buffer and a Postiz that only exist on your computer, prints how to use them, and lets you make them fail:

```sh
node web/e2e/fakes/run.ts
```

Before you open a pull request:

```sh
cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test
cd web && npm run format && npm run typecheck && npm test && npm run test:e2e
```

`npm run test:e2e` runs the sync code of several browsers against the server in `target/debug` and the same
fakes, so build the server first. The tests replace the AI programs with scripts and never use your
plan. [docs/SYNC.md](docs/SYNC.md) explains how the two sides talk to each other.

## Platform rules

`crates/rules` is the only place that knows what each platform accepts: text limits, how characters are
counted, media, threads and required settings. The server uses it as a Rust crate and the browser as
WASM, so both give the same answer.

wasm-pack puts an npm package with TypeScript types in `crates/rules/pkg`, and the web app imports it as
`piggy-rules`. `node --test crates/rules/tests/wasm.test.mjs` tests it.

```ts
import init, { check } from "piggy-rules";

await init();
const { counts, problems } = check({
  service: "buffer",
  platform: "bluesky",
  segments: [{ text: "Hello 🐷" }],
});
```

`counts[0].overflow_at` is where the text goes over the limit, ready for `text.slice()`.

## License

[MIT](LICENSE), but the [logos of the networks](web/src/channels/logos.ts) belong to their owners.

Created in [T3 Code](https://t3.codes).
