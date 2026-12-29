# Piggy: plan

Piggy is a self-hosted, local-first web app for writing a post once and publishing it to many social networks. It never talks to a social network itself: it publishes through **Buffer** (GraphQL API) and a **self-hosted Postiz** (REST API) on the same machine.

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Users | One owner per instance, one password | The owner's Claude/ChatGPT subscription may only serve the owner (see [Terms](#terms-of-service)). Multi-user would break that. |
| Server | Rust, axum, SQLite, one binary with the web build embedded | Few resources, one file to deploy. |
| Web | TypeScript, React, Vite, Dexie (IndexedDB), installable PWA | Mature offline tooling. |
| Post rules | One Rust crate, used natively by the server and as WASM in the browser | Counters must work offline and agree with the server. |
| Sync | Server-ordered change log and a client outbox (the Linear model), not a CRDT | One user, few concurrent edits. Text conflicts are merged or kept as a copy, never dropped. |
| Scheduling | Buffer and Postiz own the timers | Piggy hands over the post as soon as it is scheduled, so Piggy can be down at publish time. |
| AI | Runs the official `claude` and `codex` CLIs, already signed in on the server | Uses the subscription. Piggy never reads or stores their credentials. |
| Provider detection | Our own small module per provider, no library | It is one or two commands per CLI. The crates that exist only scan `PATH`, which does not show whether the user is signed in. |

Targets: under 30 MB RSS when idle, and no background work when nothing is due. AI runs start a CLI process (120 to 150 MB while it runs, up to 460 MB for a 40-megapixel image, 2 to 5 s), so at most one runs at a time and the rest queue.

## Layout

```
crates/rules    platform catalog, character counting, validation. No I/O. Also builds to WASM.
crates/server   axum app: auth, sync, media, publishing, AI, MCP, embedded web build
web/            the PWA
docs/           this plan, deployment, terms
```

Root `Cargo.toml` is a workspace with `members = ["crates/*"]`.

## Data model

All ids are UUIDv7 made by whoever creates the row, so the browser can create rows offline. Only the id of a channel is a hash of its service and remote id, so a channel stays the same after it was connected again or a backup was restored. [SYNC.md](SYNC.md) has the fields that browsers see.

- `post`: shared content as an ordered list of segments (`id`, `text`, `media_ids`; more than one segment is a thread), selected channel ids, variants, `origin` (the name of the token of the first agent that worked on it, or `null`), `deleted_at`. Whether it is a draft, scheduled or published follows from its deliveries.
- Variant, inside the post, by channel: content override (`null` means "follow the shared text") and the platform settings, such as a subreddit or a YouTube title.
- `connection`: `service` (`buffer` | `postiz`), API key, address. The key is stored on the server only and is never sent back to a client.
- `channel`: `service`, remote id, platform, name, the limits the service reported, settings schema, state.
- `media`: mime, size, dimensions, sha256, `alt_text`, `alt_source` (`none` | `pending` | `ai` | `user`), why the AI wrote none. Bytes live on disk, not in SQLite.
- `delivery` (`post_id`, `channel_id`): state, time, exactly what was handed over, remote id, public URL, error.
- `ai_action`: what the user changed about an AI button (label, prompt, model, position, removed). The defaults are in the web app, so they can still get better.
- `ai_settings`: default model, whether images get alt texts.
- `token`: name, hash, when it was created and last used, to five minutes.
- `seen_draft`: what agents read, as the base for merging what they write. Kept for a week.
- `setting`: key and value.

## Sync

- Every edit is written to IndexedDB first, then queued in an outbox. The UI only ever reads IndexedDB.
- `POST /api/sync/push` sends mutations. Each has a client-made id, so a resend is a no-op.
- `GET /api/sync/pull?since=<seq>` returns changes after a sequence number. `GET /api/sync/events` (SSE) only says "there is something new".
- Scalars: last write wins, per field. Text: a three-way merge against the version the client started from. If both sides changed the same words, the server's text stays and the other text is saved on the post as a conflict copy that the user can restore.
- Scheduling and publishing need the server. Offline they wait in the outbox, and the UI says so and lets the user cancel. If a scheduled time has passed by the time the request arrives, or a "publish now" is more than 15 minutes old, nothing is published: the post is marked as needing attention.

## Publishing

Per channel: `pending → submitting → scheduled → published`, or `failed`, `unknown`, `canceled`.

- **Never publish twice.** Neither API has an idempotency key for posts. If a request may have reached the service but no answer arrived (timeout, crash), the delivery becomes `unknown`. Piggy looks the post up remotely before it offers a retry, looks once more before it sends the retry, and never retries by itself. If it cannot tell whether a post is the one, it asks the user.
- **Publish exactly what the user saw.** The request to publish has the whole content. If the server has something else by then, it publishes nothing and asks.
- One failed channel does not affect the others, and can be retried alone.
- To edit a scheduled post, Piggy first deletes it remotely, which turns it back into a draft.
- If the same account is connected in both services, warn before posting to both.

**Buffer** (`https://api.buffer.com`, docs at <https://developers.buffer.com/llms.txt>)
- `createPost` takes one channel per call. `mode` is `customScheduled` or `shareNow`. Threads go in `metadata.<network>.thread`, with the first item repeated in `text`. Media is uploaded first with tus to `uploads.buffer.com`; the key needs the `account:read`, `posts:read`, `posts:write` and `assets:write` scopes. Some channels accept only `notification` scheduling: read it from the channel and tell the user they will get a reminder instead of an automatic post.
- Errors can arrive with HTTP 200, as a `MutationError` or in `errors`.
- Free plan: 3 channels, 10 scheduled posts per channel, 150 requests per 15 minutes, 600 per day, and 1,000 per channel per 30 days. So: cache channels, never poll on a timer, and check statuses in one query, only after something was due or when the user asks. After a 429, send nothing until the time that Buffer names. Show how many scheduled slots are left.

**Postiz** (`<base>/public/v1`, docs at <https://docs.postiz.com/llms.txt>)
- Send the `identifier` from `GET /integrations` as `__type`. The docs disagree with themselves on some names (`warpcast` and `wrapcast`).
- `GET /integration-settings/{id}` returns the maximum length, a JSON schema for the settings, and lookup tools (boards, flairs). Build the settings form from that schema, so that every Postiz platform works without a hand-written form.
- Creating posts is limited to 90 requests an hour. One request can carry many channels, but then one timeout makes all of them `unknown`. So Piggy sends one for each channel.

**What it costs.** Measured with a fake Buffer:

| | Requests to Buffer |
|---|---|
| Connect, or load the channels again | 2 |
| Publish or schedule one post on three channels | 3, plus one for each file, however many channels share it. A file over 48 MB takes one for each 48 MB, and one to start. |
| Ask what became of the posts that were due | 1 for up to 30 posts, and one more if posts are missing. At most 4 times by itself for each post: 20 s, 2 min, 10 min and 1 h after it was due, and only while a browser is open. |
| After a start, or after a browser brought back what a backup lacks: ask whether the scheduled posts are still there | 1 for up to 30 posts, and one more if posts are missing. Only when a browser is open. |
| Unschedule a post on one channel | 2. If Buffer does not answer clearly, up to 5, and later 1 for each time that Piggy asks again: after a minute, and then less and less often. |
| Look for a post that may have arrived already: after a request without an answer, before a retry of it, and before a `publish` that the browser sent twice and the server does not know | 1 |
| A day without publishing | 0 |

The HTTP client is `reqwest` with `rustls`, `aws-lc-rs` and the certificates of the operating system. `hyper-util` with `ring` would save 2 MB of the binary and no memory, but needs more code of our own, and `rustls` advises against `ring` by now. The client is created for the first request.

## Platforms

Everything Buffer or Postiz can publish to. A limit belongs to a (service, platform) pair, because the two services differ: Facebook is 5,000 through Buffer and 63,206 through Postiz. A limit reported by the service at run time wins over the built-in one.

- **Buffer**: Instagram, Threads, LinkedIn, X, Facebook, Google Business Profile, Mastodon, YouTube, Pinterest, Bluesky, TikTok, Substack.
- **Postiz**: X, LinkedIn, LinkedIn Page, Reddit, Instagram, Instagram Standalone, Facebook Page, Threads, YouTube, Google My Business, TikTok, TikTok Business, Pinterest, Dribbble, Discord, Slack, Kick, Twitch, Mastodon, Bluesky, Lemmy, Farcaster, Telegram, Nostr, VK, Medium, Dev.to, Hashnode, WordPress, Listmonk, Moltbook, Whop, Skool, MeWe, Tumblr.

A platform that is not in the catalog still works, with the limits the service reports.

Counting differs per network (UTF-16 units, code points, graphemes, X's weighted count, and different fixed URL lengths). See <https://developers.buffer.com/guides/character-limits.md> and <https://docs.postiz.com/general/platforms/overview>.

## Composer

- The user writes one shared text for every selected channel. Each channel also has a tab. Editing in a tab makes that channel its own copy, marked as customized, with a button to go back to the shared text.
- Each channel shows a live counter. Text past the limit is highlighted. Other problems (missing image, too many images, missing title or board, threads not supported) are listed per channel, and one tap goes to the place to fix.
- Threads: a button adds a post.
- Images: paste, drop, or pick, with an alt text field.
- It has to be comfortable on a phone.

## AI

- Providers: `claude` and `codex`. Whether they are signed in, with what, and which models they have comes from the handshake of the official SDK (`claude`), and from `codex login status` and `codex debug models`. None of these uses the plan. `codex exec` ignores the owner's configuration, which also says where the sign-in is, so Piggy names the place (file, then keyring) both to check it and to use it. The UI shows only what is usable, and how to sign in otherwise.
- The runs must use the subscription. The child gets an allow-list of environment variables, because dozens of them switch a CLI to an API key, a cloud or another server. Before every run Piggy also checks what the CLI is signed in with, and refuses everything but a subscription. No option prevents that a plan with usage credits turned on spends them after its limit: the owner decides that in the account. Piggy leaves out the models that can cost credits before that.
- The post is untrusted input, since MCP agents can write drafts. The CLIs run in an empty temporary directory, with no tools, no MCP servers, no user configuration, no saved session, a timeout, and the post on stdin. That takes more than their options for it, which `ai/claude.rs` and `ai/codex.rs` explain:
  - `claude` without tools still replaces `@path` in a prompt with the content of that file, and both CLIs know commands or skills that a text can name. So attachments are turned off, and the post is sent as JSON that has no `@` and no `$`.
  - `codex` in a read-only sandbox still has a shell that reads files, and gets the apps that are connected to the ChatGPT account. All of its features are turned off by name, and it gets a model catalog that says that the model has no tools.
  - If a CLI reports a tool anyway, for example after an update, the run is stopped and the user is told.
  - Two things cannot be turned off. `claude` tells the model the email address of the account, so Piggy refuses an answer that has it, unless the author wrote it. `codex` adds the owner's own `~/.codex/AGENTS.md` to the prompt, if there is one. A post could still get them out in other words, so the user should read an answer before publishing it.
- Every run is a process group. It is stopped on cancel, on timeout and at shutdown, with everything it started. It gets two seconds for that, because it could be renewing its sign-in.
- Default buttons: Fix grammar, Simplify, Shorten to fit, Make it punchier. The user can edit, reorder, remove, add, and reset them, and choose a default model, a model per button, or a model for one run.
- The model returns the whole new text. Piggy computes the edits itself, so offsets cannot be wrong, and groups them, so that one correction is one decision. Links, mentions, hashtags and line breaks change as a whole or not at all. The user accepts or rejects each edit, or all of them. If the text changed in the meantime, the edits move with it, and those whose words changed are dropped.
- The buttons work on the text of the open tab, and an accepted edit is saved like typing there. So in the tab of a channel only that channel gets it.
- "Shorten to fit" knows the limit of the open tab, and in the tab "All" the tightest one of the channels that use the shared text. Models count characters and platforms do not, because of links and emoji for example, so the limit is converted for this text. The answer is counted by `crates/rules`, and the user sees if it is still too long, also before they accept it.
- Alt text: when an image arrives on the server without one and the setting is on, the server describes it. The CLI gets the original file and scales it down itself, so Piggy never decodes an image. Images over 50 MB or 64 megapixels are left out, because the CLI needs up to 10 bytes of memory per pixel. What the user writes always wins. AI alt text is marked so the user can check it, and can be written again.
- A post never waits for the AI, and its alt texts never change once the user has pressed the button. [SYNC.md](SYNC.md#media) says how. Next to the button, Piggy says if the AI is not done yet.

## MCP server

Streamable HTTP at `/mcp`, with the official `rmcp` crate and revocable bearer tokens (stored hashed). Tools: list channels, get the rules for a channel, create, read, list and update drafts, and attach a file. Every write returns the validation problems, so the agent can fix them. **There is no tool to publish, schedule or delete**, and agents cannot edit a post that is no longer a draft. [MCP.md](MCP.md) has the details.

- No sessions: each request stands alone, so agents that go away leave nothing in memory.
- Writes of agents go through the same merge as those of browsers. What the agent read is the base. If the user changed the same words, chose the same setting, or removed what the agent changed, that stays.
- Files take a one-time upload address instead of base64, which a model would have to write out, or a URL, which would let an agent reach into the network of the server.
- OAuth is left out. Clients that need it, such as ChatGPT, cannot connect.

## Security

- The first run prints a one-time setup code, so that nobody else can claim a new instance.
- Password hashed with argon2. Session cookie is `HttpOnly`, `SameSite=Lax`, and `Secure` when the public URL is `https`. Plain `http` is accepted only on localhost, where Safari drops `Secure` cookies.
- Writes need an `Origin` header equal to the public URL. Sign-in is rate-limited.
- A token opens only `/mcp`, and the session cookie does not. Requests of an agent are limited for each token.
- Uploaded files are served with their sniffed type, `nosniff`, and never as HTML or SVG.
- The data directory is `0700` and the database `0600`.

## Pull requests

| # | Scope | Needs |
|---|---|---|
| 1 | Foundation: workspace, server, SQLite, sign-in, embedded web shell, PWA, CI, this plan | |
| 2 | `crates/rules`: catalog, counting, validation, WASM build | |
| 3 | Local-first: sync, media, drafts, basic composer | 1 |
| 4 | Channels and publishing: Buffer, Postiz, per-channel tabs, counters, settings, scheduling | 2, 3 |
| 5 | AI: providers, buttons, per-edit review, alt text | 3 |
| 6 | MCP server, deployment guide, terms, measured resource use | 2, 3 |

Out of scope for now: analytics, a content calendar, multiple users, Docker (the CLIs need the owner's sign-in), and AI providers other than Claude and Codex.

## Terms of service

- **Buffer and Postiz together**: allowed. Buffer offers the API on the free plan and licenses it to connect your own systems. Nothing in its terms forbids using another tool for other networks. Stay within one Buffer account: section 5.2 of its [terms](https://buffer.com/legal) forbids circumventing features of the service, and opening several free accounts to get more channels could count as that.
- **Claude**: allowed for the owner's own use. Anthropic says `claude -p` [draws from your subscription](https://support.claude.com/en/articles/15036540-use-the-claude-agent-sdk-with-your-claude-plan). It [does not allow](https://code.claude.com/docs/en/legal-and-compliance) an app to route other people's requests through a plan, or to handle Claude credentials.
- **Codex**: fine for a local or self-hosted personal tool. OpenAI has [never permitted](https://developers.openai.com/codex/app-server) hosted or commercial services to reuse a Codex sign-in. It now [recommends "Sign in with ChatGPT"](https://developers.openai.com/siwc/token-sharing-open-source) for such apps. That is a possible follow-up, and would also avoid starting a process.
