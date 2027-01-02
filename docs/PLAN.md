# Piggy: plan

Piggy is a self-hosted, local-first web app for writing a post once and publishing it to many social networks. It publishes through **Buffer** (GraphQL API) and a **self-hosted Postiz** (REST API), and to some networks **by itself**, with an account of the user there. These are Mastodon, Bluesky, Telegram, Discord, Dev.to and WordPress. Buffer and Postiz are optional. On LinkedIn, X and Instagram, the user can also publish **by hand**, with what Piggy gets ready.

## Decisions

| Topic | Decision | Why |
|---|---|---|
| Users | One owner per instance, one password | The owner's Claude/ChatGPT subscription may only serve the owner (see [Terms](TERMS.md)). Multi-user would break that. |
| Server | Rust, axum, SQLite, one binary with the web build embedded | Few resources, one file to deploy. |
| Web | TypeScript, React, Vite, Dexie (IndexedDB), installable PWA | Mature offline tooling. |
| Post rules | One Rust crate, used natively by the server and as WASM in the browser | Counters must work offline and agree with the server. |
| Sync | Server-ordered change log and a client outbox (the Linear model), not a CRDT | One user, few concurrent edits. Text conflicts are merged or kept as a copy, never dropped. |
| Scheduling | Buffer and Postiz own the timers of what they publish. Piggy owns those of its direct accounts | Piggy hands over a post as soon as it is scheduled, so Piggy can be down at publish time. Most networks do not take a post for later. So for a direct account Piggy has to run when the post is due. |
| Direct accounts | Only networks where the user can create a credential and paste it: no OAuth flow, no app review, no public callback address | One owner cannot get an app reviewed by each network, and a server at home has no public address. |
| Manual channels | For a network that only takes posts from reviewed apps, the user publishes by hand. Piggy checks the post, says when it is time, and hands over the text and the files | It needs no service, no token and no browser automation, which the networks forbid. Nothing counts as published before the user says so. |
| AI | Runs the official `claude` and `codex` CLIs, already signed in on the server | Uses the subscription. Piggy never reads or stores their credentials. |
| Provider detection | Our own small module per provider, no library | It is one or two commands per CLI. The crates that exist only scan `PATH`, which does not show whether the user is signed in. |

Targets: under 30 MB RSS when idle, and no background work when nothing is due, except one look at the clock each minute while a direct account has a scheduled post. AI runs start a CLI process (120 to 150 MB while it runs, up to 460 MB for a 40-megapixel image, 2 to 5 s), so at most one runs at a time and the rest queue.

Measured with a release build:

| RSS | macOS, arm64 | Linux, x86-64 |
|---|---|---|
| Idle after a start | 8 MB | 13.5 MB |
| After setting the password, or signing in | 29 MB, until a restart | 13.6 MB |
| With an open browser | 11 MB | 2 MB more |
| After 100 calls of an agent | 13 MB | 15.3 MB |
| CPU in 30 s with an open browser and nothing to do | less than 0.01 s | |
| Program file | 12.2 MB, 2.4 MB of it for MCP | 16.6 MB |

Hashing a password takes 19 MB for a moment, and a large photo more. glibc keeps such blocks for the next time, so Piggy
tells it to give them back at once. On macOS there is no such call that works, but the system takes the memory when another
program needs it.

## Layout

```
crates/rules    platform catalog, character counting, validation. No I/O. Also builds to WASM.
crates/server   axum app: auth, sync, media, publishing, AI, MCP, embedded web build
web/            the PWA
deploy/         the systemd unit
docs/           this plan, sync, MCP, deployment, terms
```

Root `Cargo.toml` is a workspace with `members = ["crates/*"]`.

## Data model

All ids are UUIDv7 made by whoever creates the row, so the browser can create rows offline. Only the id of a channel is a hash of its service and remote id, so a channel stays the same after it was connected again or a backup was restored. For a direct account, the remote id is made of the network, the server and the id of the account there, of the chat on Telegram, or of the channel and the bot on Discord. For a manual channel, it is made of the network and the name that the user gave it. [SYNC.md](SYNC.md) has the fields that browsers see.

- `post`: shared content as an ordered list of segments (`id`, `text`, `media_ids`; more than one segment is a thread), selected channel ids, variants, `origin` (the name of the token of the first agent that worked on it, or `null`), `edited_at`, `deleted_at`. Whether it is a draft, scheduled or published follows from its deliveries.
- Variant, inside the post, by channel: content override (`null` means "follow the shared text") and the platform settings, such as a subreddit or a YouTube title.
- `connection`: `service` (`buffer` | `postiz`), API key, address. The key is stored on the server only and is never sent back to a client.
- `account`: the login of a direct account as JSON, by its channel, and why the last check failed. The login goes to the network and nowhere else.
- `channel`: `service` (`buffer` | `postiz` | `direct`), remote id, platform, name, the limits the service reported, settings schema, state. A manual channel is a `direct` one that always reminds the user, without an `account`.
- `media`: mime, size, dimensions, sha256, `alt_text`, `alt_source` (`none` | `pending` | `ai` | `user`), why the AI wrote none. Bytes live on disk, not in SQLite.
- `delivery` (`post_id`, `channel_id`): state, time, exactly what was handed over, the texts as the user wrote them if they have names from the address book, remote id, the posts of a thread that are out, what a network recognizes the post by, an earlier attempt that may have arrived, public URL, error.
- `ai_action`: what the user changed about an AI button (label, prompt, model, position, removed). The defaults are in the web app, so they can still get better.
- `ai_settings`: default model, whether images get alt texts.
- `posting_times`: when the user usually posts, as times on the clock with their days of the week.
- `person`: somebody in the address book, with a name and what to write for them on each network.
- `channel_group`: accounts that belong together, with a name and the ids of the channels. `group` is a word of SQL.
- `token`: name, hash, when it was created and last used, to five minutes.
- `subscription`: where a browser gets its notifications, and its keys for them. It belongs to a session.
- `push_key`: what the push services know this Piggy by.
- `known_problem`: the deliveries that need the user, and that they have heard of, with the request that went wrong, and how.
- `seen_draft`: what agents read, as the base for merging what they write. Kept for a week.
- `setting`: key and value.

## Sync

- Every edit is written to IndexedDB first, then queued in an outbox. The UI only ever reads IndexedDB.
- `POST /api/sync/push` sends mutations. Each has a client-made id, so a resend is a no-op.
- `GET /api/sync/pull?since=<seq>` returns changes after a sequence number. `GET /api/sync/events` (SSE) only says "there is something new".
- Scalars: last write wins, per field. Text: a three-way merge against the version the client started from. If both sides changed the same words, the server's text stays and the other text is saved on the post as a conflict copy that the user can restore.
- "Next free time" is the first posting time in the next year for whose minute this browser knows no other post, on any channel. The browser finds it, also offline, in the time zone of the device. It is only a suggestion: two devices that are offline can choose the same time. If it is not the one any more that the page showed when the user chose it, the button publishes nothing. Piggy names the new one and waits for another press.
- The page "Scheduled" lists the posts by day, and between them the free posting times by the same rule: those of today and the six days after it, because posting times come back each week, and at least three, but never only a part of a day. The link of a free time has the time in the address of the new draft. So it survives a reload, and nothing is stored for a draft that stays empty. In the draft, it is like a time that the user has typed: nobody keeps it free, and it is refused once it has passed.
- Scheduling and publishing need the server. Offline they wait in the outbox, and the UI says so and lets the user cancel. If a scheduled time has passed by the time the request arrives, or a "publish now" is more than 15 minutes old, nothing is published: the post is marked as needing attention. Only on a direct account does a scheduled post have the 15 minutes too, and on a manual channel nothing is ever too late. Another time for a scheduled post also waits in the outbox, and the same goes for it. Until it arrives, the old time counts, and the UI says so.

## Publishing

Per channel: `pending → submitting → scheduled → published`, or `failed`, `unknown`, `canceled`. A direct account has no `scheduled`, because nobody else holds the post. On a manual channel, a post goes from `pending` to `unknown` when it is due, because only the user knows whether it is there, and from there to `published` or `canceled`.

- **Never publish twice.** Buffer and Postiz have no idempotency key for posts. If a request may have reached the service but no answer arrived (timeout, crash), the delivery becomes `unknown`. Piggy looks the post up remotely before it offers a retry, looks once more before it sends the retry, and never retries by itself what could have arrived. If it cannot tell whether a post is the one, it asks the user.
- **Publish exactly what the user saw.** The request to publish has the whole content. If the server has something else by then, it publishes nothing and asks.
- One failed channel does not affect the others, and can be retried alone.
- Another time for a post that Piggy holds itself is one step: the post stays scheduled, and its content stays as it is. “Now” is one of the choices, and never chosen from the start. If Buffer or Postiz has it for one of the channels, the user has to take it back first.
- To edit a scheduled post, Piggy first takes it back, which turns it into a draft again. If Buffer or Postiz has it, Piggy deletes it there.
- If the same account is connected in more than one way, warn before posting to both.

**Buffer** (`https://api.buffer.com`, docs at <https://developers.buffer.com/llms.txt>)
- `createPost` takes one channel per call. `mode` is `customScheduled` or `shareNow`. Threads go in `metadata.<network>.thread`, with the first item repeated in `text`. Media is uploaded first with tus to `uploads.buffer.com`; the key needs the `account:read`, `posts:read`, `posts:write` and `assets:write` scopes. Some channels accept only `notification` scheduling: read it from the channel and tell the user they will get a reminder instead of an automatic post.
- Errors can arrive with HTTP 200, as a `MutationError` or in `errors`.
- Free plan: 3 channels, 10 scheduled posts per channel, 150 requests per 15 minutes, 600 per day, and 1,000 per channel per 30 days. So: cache channels, never poll on a timer, and check statuses in one query, only after something was due or when the user asks. After a 429, send nothing until the time that Buffer names. Show how many scheduled slots are left.

**Postiz** (`<base>/public/v1`, docs at <https://docs.postiz.com/llms.txt>)
- Send the `identifier` from `GET /integrations` as `__type`. The docs disagree with themselves on some names (`warpcast` and `wrapcast`).
- `GET /integration-settings/{id}` returns the maximum length, a JSON schema for the settings, and lookup tools (boards, flairs). Build the settings form from that schema, so that every Postiz platform works without a hand-written form.
- Creating posts is limited to 90 requests an hour. One request can carry many channels, but then one timeout makes all of them `unknown`. So Piggy sends one for each channel.

**Direct accounts** (`services/direct.rs`, and one file for each network in `services/direct/`)
- An account is a channel, and there can be several of one network. Piggy tries the login before it stores it. If the network does not take it any more, the channel says so, and connecting it again keeps the channel.
- A post for later stays in Piggy until it is due. So taking it back is certain, and possible until the last second. The same goes for another time.
- While a post is waiting, Piggy looks at the clock once a minute, because its timers stand still while the computer sleeps. Otherwise it has no timer.
- If Piggy was down, or the network cannot be reached, says that it is too much, or has a problem before the request that publishes, Piggy tries again until 15 minutes after the chosen time. Nobody watches a scheduled post, and nothing was published. After that, it asks the user. An upload that has started in time can take until an hour after it.
- What names a post at the network comes from the id of the `publish` and the place in the thread, never from chance or from the text. A retry with the same content keeps the id of the first `publish`: if that attempt was only slow, the network answers with it instead of publishing the same twice. Browsers know the id too, so a restored backup uses the same names. On Bluesky, the name comes from the id of the post instead, so all of its versions have the same.
- The posts of a thread go out one by one, except on Bluesky, and Piggy stores each one. If one fails, or the account is removed or connected again in between, the rest is not sent later: the thread is `published`, and `error` says what is missing.
- Files are uploaded for each post, because a network does not always let two posts share them. Dev.to does, and only takes a few images in an hour, so there they are uploaded once.
- Not every network lets Piggy look for a post. There, nothing is sent again unless the network certainly did not take it. In every other case Piggy asks the user at once and only once, with a link to the place if it knows one.

**Mastodon** (docs at <https://docs.joinmastodon.org/client/intro/>)
- The access token comes from an application that the user creates on their server, under Preferences → Development. It needs `profile`, `read:statuses`, `write:statuses` and `write:media`, or the wider `read` and `write`. Piggy checks that when it connects.
- The server says how long a post can be. A content warning counts too, in every post of a thread.
- If Mastodon is still processing an upload and a status check fails temporarily, Piggy asks about the same file up to twice more before retrying the post.
- `Idempotency-Key` keeps a server from publishing the same post again within an hour. Piggy does not rely on it: it looks for a post among the last 400 of the account, by its original text, its content warning and the number of its files. If another application has written a post like that, the user has to look: the account can have been connected again with another one. If the user has deleted the post, a server refuses it for the rest of the hour, and Piggy says so.
- A server can answer as if it had published a post that it takes for spam. So Piggy asks for each post once more after it published it. Only the same answer twice says that the post is not there. If that stays unclear, Piggy goes on with a thread, because the next post is a reply, and a server refuses a reply to a post that it does not have. After the last post, Piggy looks for it.
- With a content warning, every post needs text, because Mastodon would show the warning as the text. An alt text can have 1,500 characters, because servers before version 4.4 do not take more.

**Bluesky** (docs at <https://atproto.com/specs/xrpc> and <https://bsky.network/docs/about-bluesky-content/post-richtext>)
- Piggy counts the text after trimming it. Before sending the thread it checks that the whole request fits in 1,000,000 bytes and 200 writes. Adding or removing a rule about who can reply takes one of those writes.
- The user enters a handle and an app password. Piggy refuses anything that does not look like an app password, so the password of the account never leaves it. The server of the account comes from its handle, over its DID, which stays the same when the account gets another handle or another server.
- Logging in is only allowed a few times a day. So Piggy exchanges the app password for a session once, stores it with the login, and renews it when the server says that it is over. That is a 400, not a 401. A session gives the next one only once, so for each account only one request at a time renews it. If that fails, Piggy uses the app password again.
- A post or a whole thread is one `applyWrites`, which the server does as a whole or not at all. Piggy chooses the key of each post and works out its hash, because the next post of a thread has to name both. The key comes from the id that the post has in Piggy, so a post can only be online once, whatever Piggy has forgotten. It also shows when somebody began to write the post. If there is a post with a key already, nothing is written, and the server only says that it has a problem. So after an answer like that, Piggy looks for the keys before it says anything.
- Who can reply is a record of its own, with the key of the first post. The app of Bluesky deletes a post without it, and it would count for the next version too. So before it publishes, Piggy asks whether there is one, and replaces or deletes it in the same `applyWrites`.
- Bluesky does not look for links, mentions and hashtags in a text. Piggy finds them, says where they are, in bytes, and makes long links shorter, like the app does. A mention of a handle that nobody has stays text.
- Everybody can load the original file of a picture. So Piggy takes out what the camera has written into it, such as the place. Only the colors stay. More than four pictures go out as a gallery, which older apps do not show.
- Bluesky takes pictures of up to 2 MB, and does not look at how the camera was held. So Piggy turns a photo that lies on its side, and makes a picture that is too large smaller. The result has at most 4,000 pixels on its longer side, and is a JPEG file, or a PNG file if a part of it is transparent. All other pictures go out with the same pixels. The colors of a picture that was made for printing (CMYK) can shift, because the result is always red, green and blue. The one in the media library never changes, and the other networks get that one.
- Piggy does this when the post goes out, for one picture at a time. A photo with 12 megapixels needs 80 MB of memory for one or two seconds, one with 64 megapixels 260 MB, and the largest PNG and WebP files up to 350 MB. So the limits are 50 MB and 64 megapixels, and Piggy says so before it publishes. A progressive JPEG file, a WebP file and a picture with 16 bits for each color need more memory for each pixel, and have about 28, 42 and 21 megapixels at most. An animated picture would become a still one, so Piggy refuses it if it has more than 2 MB. It only says these two things when the post goes out.
- A video goes to a service of its own, with a token that only allows this. The upload may take 40 minutes, and then Piggy asks every three seconds whether the video is converted, for ten minutes at most, because the token does not work much longer. Piggy takes the place out of a video too, where phones and cameras write it (`udta` and `meta` in `moov`). It does not look for one in the pictures and sounds, or in a track of its own, as some action cameras and drones write it.
- Left out: a preview for a link. The app loads the page for it, and Piggy would have to get pages from any address.

**Telegram** (Bot API, docs at <https://core.telegram.org/bots/api>)
- Piggy sends plain text to a whole channel or group. It refuses links to topics, comments and channel direct messages. In a forum, a link to a message can also be a link to a topic, so use the group name or id, or let Piggy find the group.
- The user creates a bot with @BotFather, and adds it to a channel or a group. The login is the token of the bot and one chat, so each chat is a channel of its own. A private chat has no name to enter. So Piggy can ask Telegram what happened to the bot in the last 24 hours (`getUpdates`), and shows the chats. Telegram gives at most the 100 oldest updates, so a chat can be missing, and Piggy says so. The user can also enter a link. Piggy stores nothing of that, and the updates stay there for other programs.
- The token is a part of every address. So no address gets into an error or a log.
- There is no idempotency key, and a bot cannot read what it has sent. Only an error that Telegram explains itself, and a connection that ended before Piggy had read the last byte of the files, say that nothing was published. A lost answer, an answer without sense and an error of a proxy are `unknown` at once, and only the user can say what became of the post. The same goes for a post that was due while Piggy was not running: the database could be a backup, and the post could be out already.
- Telegram answers with the same errors if only a part of an album went out. So Piggy checks the token, the chat and the rights of the bot before it claims a post with an album, or a thread with files. After that, every error of an album is unclear.
- Telegram counts Unicode code points and takes 4,096 in a text message or 1,024 in a caption. Postiz checks messages in UTF-16 units, so a text without media can fit fewer emoji there. Captions have the same limit on both routes, including replies.
- A post can have 10 files with 49 MB together: the docs only have a limit of 50 MB for each file, but Telegram takes no more than that for the whole request. The docs name no formats for images, so Piggy only allows JPEG and PNG, and MP4 for videos.
- A thread is a chain of replies, a second apart, because a chat takes about one message per second. Nothing keeps that second between two posts. If Telegram wants Piggy to wait (`retry_after`), a thread that has begun waits up to a minute, and everything else is tried again later.
- A group that becomes a supergroup gets another id. Telegram names it (`migrate_to_chat_id`) when Piggy sends there, or asks for the number of members, and Piggy follows. The channel keeps the id that the group had when it was added, and Piggy stores the other one next to it. So it knows the group by both when the user connects it again. If that is with another bot, which cannot know the old id, Piggy asks with the login that it has.
- There are no alt texts. Piggy says so if a post has some.

**Discord** (docs at <https://docs.discord.com/developers/reference>)
- The user makes an application with a bot, and adds the bot to their server. The login is the token of the bot and one channel, so each channel of the server is a channel in Piggy, and so is each bot in it: a bot only knows for sure which messages it has written itself. With the token, Piggy finds the text and announcement channels that the bot can see, and makes the link that adds it to a server with exactly the permissions that it needs.
- The bot needs View Channel, Send Messages and Read Message History. Without the last one, Discord does not refuse to list messages, but lists none, and Piggy would take that for "not published". So it asks Discord for the permissions when it connects, before anything goes out, and after a list with nothing in it. Without Attach Files, the channel works for posts without files, and says so.
- `nonce` with `enforce_nonce` keeps Discord from publishing the same message again "in the past few minutes". Piggy sends one that is made of the key, the channel and the place in the thread, because a bot can write the same into several channels. It does not rely on it: it looks for a post among the messages of the bot in the channel, by text, time, files and the message that it answers. The name of a file has its id in Piggy in it. The nonce is no help here, because Discord does not send it again. The id of a message has its time in it, so Piggy can jump over what came long after. A clock that is wrong by up to 80 minutes does not hide the post, but then the user has to say whether it is this one. Piggy reads at most 10 pages of 100 messages for each look.
- Discord gives back a message for its nonce even if somebody deleted it since. So Piggy asks after every post whether the message is there. Only "Unknown Message" twice means that it was deleted. If the answer is unclear, Piggy does the same as for Mastodon.
- Two channels of a server can have the same name. Then Piggy adds the category to their names, or the id if they have the same one or none.
- A text can have 2,000 characters, counted in code points. A post can have 10 files. The docs have a limit of 20 MiB for each file and of 25 MiB for the whole request, so Piggy takes 20 MB and 24 MB. The files are a part of the request, so only an error that Discord explains itself, and a connection that ended before Piggy had read the last byte of them, say that nothing was published.
- A thread is a chain of replies. The threads of Discord are places of their own for a conversation, and Piggy does not use them.
- Discord formats Markdown. Piggy sends the text as it is, and says so in the settings of a post.
- Mentions notify nobody (`allowed_mentions` is empty), because an AI agent can have written the text. A message in an announcement channel is not sent on to the servers that follow it. The user can do that on Discord.

**Articles, on Dev.to and WordPress**
- Before changing a known draft on a retry, Piggy checks again that it is still a draft. Someone can publish it while the files upload, or even while the change is on its way. If the answer shows that it is no longer a draft, Piggy checks what happened before trying to publish it.
- An article is a draft at the network first, which visitors do not see. Piggy stores its id before it publishes it, and publishes it by that id. Doing that twice changes nothing, so a retry cannot publish the same article twice, and a look for it is certain. Piggy still compares what is online with what it expects there, because the draft can have got something else since. A retry puts its own text into the draft that is there. Until then, Piggy keeps what is in the draft, because the user can publish it at the network.
- Until it is published, the draft has a mark with the `key` of the delivery. If the answer to the request that made it got lost, Piggy looks for this mark and stores the id it finds before changing the draft. If someone removes the mark before Piggy learns the id, the draft can go unrecognized.
- Everybody can load the files of an article. So Piggy takes out of images and videos what it takes out of them for Bluesky, and draws a photo again if it lies on its side. That is why an image can have 50 MB (25 MB on Dev.to) and 64 megapixels here too. GIF and WebM files go out as they are, because cameras do not make them.
- The first image is the cover, and the others come below the text. The API of Dev.to takes no alt text for the cover, so the settings of a post say that there is none. Piggy does not take over how much of an article AI wrote from the one before, because the user has to say that each time.
- If publishing fails for good, or if the user takes the post back after a first try, the draft stays at the network. Piggy says so with a link, and the user can delete it there.

**Dev.to** (docs at <https://developers.forem.com/api/v1>, and <https://github.com/forem/forem> for what they leave out)
- It takes one change in a second, so Piggy waits a second before each one. It takes 10 images in an hour, so an article can have 10 at most. It refuses an image with a side of more than 4,096 pixels, so Piggy makes that smaller.
- The mark is the title of the draft. Dev.to makes the address of an article from the title that it has when it is published.
- When someone takes an article back, Dev.to keeps the old publication date and address. Piggy checks the publication status in the list of articles before publishing such a draft again.
- Piggy looks for an article in one list, which has the drafts before the newest articles. It asks for 300, because every one of them comes with its text.
- A text that starts with `---` has settings in it, which would count instead of those in Piggy. So the rules refuse it.
- Dev.to wants to know how much of an article AI wrote, so the user has to choose it.

**WordPress** (docs at <https://developer.wordpress.org/rest-api/>)
- Only for sites that take an application password, over HTTPS. That is WordPress 5.6 or newer, unless a plugin or the server prevents it. Sites on WordPress.com [need a paid plan](https://wordpress.com/support/security/two-step-authentication/application-specific-passwords/) for it. Piggy asks the site where its API is, so it also works without pretty permalinks.
- WordPress takes HTML. Piggy makes it from the Markdown with `pulldown-cmark`. HTML in it stays the text that was typed, because an agent can have written it, and because `Vec<String>` is not a tag. The same goes for titles, excerpts and tags. WordPress would run a shortcode such as `[video]` in the text, so Piggy writes `[` as `&#91;`, which looks the same on the page.
- The mark is the slug of the draft. It also has the id of the user, because editors of a site see the drafts of each other. When Piggy publishes it, it empties the slug, and WordPress makes one from the title.
- The link to a draft leads to the page where the user can change it, at the address of WordPress itself. That can be another one than the address of the site.
- Tags are names, and Piggy creates those that the site does not have. Categories come from the site: `POST /api/channels/{id}/lookup` asks for the 100 that have the most posts.
- A retry uses the files again that are still on the site. An article that the user edited in between gets its files again, because the alt text belongs to the file there. The first ones stay in the media library of the site.
- WordPress leaves out a cover or a category that it does not have, and does not say so. So Piggy compares them with the answer.
- An answer that is not from WordPress, for example from a firewall in front of it, never counts as a "no" to the request that publishes. A plugin can fail after the post is public, so Piggy also looks at the post after an error of WordPress.

**Manual channels** (`manual.rs`)
- They are entries in the catalog like all others, so drafts, counters, checks, the address book, posting times and agents need nothing new. Piggy never sends a request to their networks.
- They wait for their time like direct accounts, with the same look at the clock. Being late is harmless, because nothing goes out by itself. So a post that was due while Piggy was off still waits for the user.
- The user needs the network and not Piggy to publish. So a browser also shows that it is time when it cannot reach the server, and what the user says waits in the outbox like everything else.
- The web app has one main button, which goes as far as the network allows. X and LinkedIn have an address that starts a post with a text, but nothing takes files that way. LinkedIn does not document its address, and its app ignores the text. So on a phone or a tablet, which is a device whose main pointer is coarse, everything but a text for X goes to the share sheet of the system. A computer can have a share sheet, too, but not with these networks.
- The share sheet gets the files without the text, because some apps drop one of them when both are shared together. The same press copies the text for that, and also if the address has it. The page only says that the text was copied once the browser says so.
- An address goes without a text that is too long for it, because LinkedIn and X would answer with an error.
- Images are read before the press, because Safari can refuse the share sheet if something takes time in between. A video is only loaded when the user asks for it, and then the browser can want a second press.
- The share sheet is not in every browser, and can refuse files: Chrome takes up to 10 and 50 MB, and no `.mov`. So there is always a copy button for each text and a download for each file.
- There is no login, so nobody checks the name that the user enters. The same name on the same network is the same channel, also after it was removed.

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

The HTTP client is `reqwest` with `rustls`, `aws-lc-rs` and the certificates of the operating system. `hyper-util` with `ring` would save 2 MB of the binary and no memory, but needs more code of our own, and `rustls` advises against `ring` by now. The client is created for the first request. An answer can take 90 seconds, because a service that publishes a post can be slow. When the user waits for a login, a test or a lookup, it is 20 seconds, and 75 seconds for all requests together, so that the browser still hears what is wrong.

## Notifications

Posts on direct accounts go out while no browser is open, so Piggy has to say when one needs the user. It uses [Web Push](https://www.rfc-editor.org/rfc/rfc8030), with the encryption of [RFC 8291](https://www.rfc-editor.org/rfc/rfc8291) and the signature of [RFC 8292](https://www.rfc-editor.org/rfc/rfc8292) (VAPID). That is about a hundred lines with `aws-lc-rs`, which is there for TLS anyway.

- **Only problems.** A delivery needs the user if nothing happens any more without them: it was not published, or only the beginning of a thread, or nobody but the user can find out, or Piggy cannot do it within an hour, or it waits for an account that does not accept the login. Next to "Scheduled", the web app also counts posts that Piggy has only just begun to look for, and those that wait for an account that the user has removed.
- **One message for each post**, with all its channels. Piggy waits three seconds, because they often fail together. If an account does not accept the login, that is one message too, however many posts wait for it.
- **Lost rather than wrong.** What Piggy tells is stored before it is sent, so nothing is told twice, also after a crash. It sends one message after the other, and looks before each one what is wrong by then and who wants to know. If no push service can take a message, it tries again after pauses that grow up to an hour. A problem that is over and comes back is a new one, but not if Piggy has only looked for the same post once more. Another problem of the same post is news too: first its account does not accept the login, and once that is repaired, the network refuses the post.
- **Not what the user sees anyway**: what they change or answer themselves, what their own test of an account finds, what goes wrong in the first 30 seconds while a browser is open, and what was there before the first browser turned notifications on. But if a new time arrives too late, so that a scheduled post does not go out, that is news. So is the time of a post by hand, also if it comes that soon.
- **Apart from publishing.** A task of its own reads what the publisher has stored, and sleeps until something changes. A push service that does not answer holds up nothing but other notifications.
- Buffer and Postiz are still asked only while a browser is open, so what goes wrong there after Piggy has handed a post over can be told late.
- **When it is time to publish by hand**, too, once for each post. This also waits for the user, and is no problem.
- A tap opens the post in a window that is there already, which goes to the page without loading again.
- Each start of the web app compares the address that the server has of the browser with the real one, because browsers can change it.

## Platforms

Everything Buffer, Postiz or Piggy itself can publish to. A limit belongs to a (service, platform) pair, because the services differ: Facebook is 5,000 through Buffer and 63,206 through Postiz. A limit reported by the service at run time wins over the built-in one.

- **Buffer**: Instagram, Threads, LinkedIn, X, Facebook, Google Business Profile, Mastodon, YouTube, Pinterest, Bluesky, TikTok, Substack.
- **Postiz**: X, LinkedIn, LinkedIn Page, Reddit, Instagram, Instagram Standalone, Facebook Page, Threads, YouTube, Google My Business, TikTok, TikTok Business, Pinterest, Dribbble, Discord, Slack, Kick, Twitch, Mastodon, Bluesky, Lemmy, Farcaster, Telegram, Nostr, VK, Medium, Dev.to, Hashnode, WordPress, Listmonk, Moltbook, Whop, Skool, MeWe, Tumblr.
- **Direct accounts**: Mastodon, Bluesky, Telegram, Discord, Dev.to and WordPress (a site of the user).
- **Manual channels**: LinkedIn, X and Instagram. Their limits are those of the websites and apps for an account that does not pay, and not those of an API.

Left out as direct accounts. Buffer or Postiz can still publish to most of them, and the user to some of them by hand:

| Network | Why |
|---|---|
| X, LinkedIn, Facebook, Instagram, Threads, TikTok, YouTube, Pinterest, Reddit and others | They need an OAuth app, and most of them a review of it. |
| Slack | Its docs do not say whether others can see an uploaded image that stays private. |
| Nostr | It takes many crates, a file host of somebody else, and a key that cannot be revoked. |
| Lemmy | There is no way to be sure that a post did not arrive. |
| Hashnode | Its API needs a paid plan since May 2026. |
| Medium | It gives out no new tokens. |
| Listmonk | It sends newsletters. |

A platform that is not in the catalog still works, with the limits the service reports.

Counting differs per network (UTF-16 units, code points, graphemes, X's weighted count, and different fixed URL lengths). See <https://developers.buffer.com/guides/character-limits.md> and <https://docs.postiz.com/general/platforms/overview>.

## Composer

- The user writes one shared text for every selected channel. Each channel also has a tab. Editing in a tab makes that channel its own copy, marked as customized, with a button to go back to the shared text. If every channel has its own, the tab of the shared text says that no channel gets it.
- A draft without a channel offers those that have the last post or are about to get it, if that saves a press. It is a button, and not the usual choice, because a channel that nobody chose could get a post. Drafts do not count, because the user may not be done with them, and an agent can choose channels too. The browser finds them in the deliveries and the outbox when the page opens, so nothing new is stored. From then on, a channel can only drop out of the button, because the user can be about to press it.
- If there are groups of accounts, a draft shows those of one group, and every other channel that gets the post. Another group takes over the post: an account gives its place to the one on the same network, unless the group has none or several there. Its settings in this post move with it if both are in the same service, but not what only one account has, such as a board. A notice says what did not move. Channels that have the post already stay, and until the browser has all accounts, nothing moves. The browser remembers the last group for new drafts. The groups are buttons, and not a choice with the arrow keys: on the way to another group, the post would lose the accounts that one in between does not have.
- Channels have the logo of their network, in the color of the text, because some owners do not allow other ones. The logos are in the app, so nothing comes from other servers.
- Each channel shows a live counter. Text past the limit is highlighted. Other problems (missing image, too many images, missing title or board, threads not supported) are listed per channel, and one tap goes to the place to fix.
- Threads: a button adds a post at the end, and one in each post adds another below it, like Ctrl+Shift+Enter. Another one appears at a text that is too long, and splits it into posts that fit every channel of the open tab. It cuts between paragraphs, else between lines, sentences or words, and never in a link, a mention or a hashtag. An undo puts the posts together again, with what was written in them since. A text that a platform without threads gets too can only be split in the tab of another channel.
- Below the field for a time, one press fills in the usual ones: in an hour, tomorrow at 9:00 and next Monday at 9:00.
- A list calls a post by its first words: those of the shared text, else those that a chosen channel has of its own, else what is attached, such as “Image: The red barn”.
- Every post can be copied to a new draft, whatever became of it. The user has to say again what has to be true each time: how much AI wrote, and where the text was first.
- Images: paste, drop, or pick, with an alt text field. A post does not go out while the same window is still storing one of its files, but a file that another window is storing does not hold it back.
- `@{Alice Rossi}` stands for somebody in the address book. `crates/rules` puts their handle, or other words, in its place for each channel, so the counters, the checks and the server agree on what goes out. The brackets keep it apart from a handle that the user writes. Most of what code has there is no name, as in `@{ a = 1 }`. Some of it looks like one, as in `HEAD@{1}`. So a name that nobody has goes out as it is, with a warning.
- A post keeps the name, also when it is split or copied, and a delivery has the text that goes out. So a new handle counts for every draft, and for no post that is scheduled or published.
- Other apps can share to Piggy, see [below](#sharing-to-piggy).
- It has to be comfortable on a phone.

## Sharing to Piggy

An installed Piggy is in the share menu of the system (`share_target` in the manifest, which Chrome knows). A link to
`/share` with `title`, `text` and `url` does the same without files.

- The share menu sends a form with `POST /share`. The service worker stores it as it is in a cache (`piggy-shares`), and opens
  `/share?id=…`. So it works offline, and while nobody is signed in. The page makes the draft and forgets the form. If it
  went away before that, the next start of the app does it. What is still there after a week is deleted, and so is all of
  it when the user signs out.
- A share is stored as a whole or not at all. If the browser cannot store it, it waits, and the user can try again or delete
  it.
- Only a share whose page the user had in front of them can become a draft. The page marks it, whatever it shows. Another
  website can send any number of forms and go on before a page shows. Of those that nobody saw, the service worker keeps
  only the last three, whose pages may still load. A start of the app deletes them once they are an hour old.
- A page takes all shares that wait. Each one that fits becomes a draft that says itself what it misses. The newest one
  opens, and a notice says how many there are, and why another one is none.
- The page reads the form itself. `formData()` needs as much memory as the files have bytes, which a phone may not have for
  a video.
- The draft is stored at once, like everything that the user writes. If it only was there after a tap, a phone that closes
  the app would lose what was shared. The price is that another website can start a draft too, because nothing tells its
  link or form from a share. But it gets no further than that: it is a new draft with plain text and files and without
  channels, it opens in front of the user, and one tap deletes it. Its images can get alt texts of the AI, like all others.
  A website can go to Piggy instead of its own page, which makes one draft without a click. It cannot use the window again in
  which it opened Piggy (`Cross-Origin-Opener-Policy`), and a popup blocker lets it open one or two others for a click.
- The id of the draft is the one of the share, so a reload, the way back and a second window make no other one. A link gets
  its id from the page, which puts it into the state of the history. An id in the address could come from another website.
  Two shares are never taken for the same one, also if they look like it: cameras reuse the names of photos, and a draft
  too many is harmless.
- If there is no service worker yet, or an old one, the form goes to the server. That does not store it, because nobody may
  be signed in. It answers with a page that says so, and what to do.

## AI

- Providers: `claude` and `codex`. Whether they are signed in, with what, and which models they have comes from the handshake of the official SDK (`claude`), and from `codex login status` and `codex debug models`. None of these uses the plan. `codex exec` ignores the owner's configuration, which also says where the sign-in is, so Piggy names the place (file, then keyring) both to check it and to use it. The UI shows only what is usable, and how to sign in otherwise.
- The runs must use the subscription. The child gets an allow-list of environment variables, because dozens of them switch a CLI to an API key, a cloud or another server. Before every run Piggy also checks what the CLI is signed in with, and refuses everything but a subscription. No option prevents that a plan with usage credits turned on spends them after its limit: the owner decides that in the account. Piggy leaves out the models that can cost credits before that.
- The post is untrusted input, since MCP agents can write drafts. The CLIs run in an empty temporary directory, with no tools, no MCP servers, no user configuration, no saved session, a timeout, and the post on stdin. That takes more than their options for it, which `ai/claude.rs` and `ai/codex.rs` explain:
  - `claude` without tools still replaces `@path` in a prompt with the content of that file, and both CLIs know commands or skills that a text can name. So attachments are turned off, and the post is sent as JSON that has no `@` and no `$`.
  - `codex` in a read-only sandbox still has a shell that reads files, and gets the apps that are connected to the ChatGPT account. All of its features are turned off by name, and it gets a model catalog that says that the model has no tools.
  - If a CLI reports a tool anyway, for example after an update, the run is stopped and the user is told.
  - Two things cannot be turned off. `claude` tells the model the email address of the account, so Piggy refuses an answer that has it, unless the author wrote it. `codex` adds the owner's own `~/.codex/AGENTS.md` to the prompt, if there is one. A post could still get them out in other words, so the user should read an answer before publishing it.
- Every run is a process group. It is stopped on cancel, on timeout and at shutdown, with everything it started. It gets two seconds for that, because it could be renewing its sign-in.
- The buttons are in the "AI" menu below the text. Default ones: Fix grammar, Simplify, Shorten to fit, Make it punchier. The user can edit, reorder, remove, add, and reset them, and choose a default model, a model per button, or a model for one run.
- The model returns the whole new text. Piggy computes the edits itself, so offsets cannot be wrong, and groups them, so that one correction is one decision. Links, mentions, names of the address book, hashtags and line breaks change as a whole or not at all. The user accepts or rejects each edit, or all of them. While the user goes on typing, the edits move with the text, and those whose words changed are dropped. If the text becomes another one in any other way, for example on another device or in another tab, Piggy drops the run, the review and its "Undo", and says so. An edit can only follow a text if it sees every change of it, and a wrong one is worse than one more press.
- The buttons work on the text of the open tab, and an accepted edit is saved like typing there. So in the tab of a channel only that channel gets it. A run goes on while another tab is open, and its review is there when the user comes back. Every text can have a run of its own, and the server does one after the other. To leave the page cancels them, and so does taking out their channel or their post of the thread.
- "Shorten to fit" knows the limit of the open tab, and in the tab "All" the tightest one of the channels that use the shared text. Models count characters and platforms do not, because of links and emoji for example, so the limit is converted for this text. The answer is counted by `crates/rules`, and the user sees if it is still too long, also before they accept it.
- Alt text: when an image arrives on the server without one and the setting is on, the server describes it. The CLI gets the original file and scales it down itself, so Piggy does not decode it. Images over 50 MB or 64 megapixels are left out, because the CLI needs up to 10 bytes of memory per pixel. What the user writes always wins. AI alt text is marked so the user can check it, and can be written again.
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
- Writes need an `Origin` header equal to the public URL. Sign-in is rate-limited, and changing the password has the same limit.
- A new password ends all other sessions, and whatever they still ask for is refused. Agents keep their tokens: those have nothing to do with the password, and can be revoked one by one.
- A token opens only `/mcp`, and the session cookie does not. Requests of an agent are limited for each token.
- Notifications are encrypted for the browser, so its push service cannot read them. It sees the public URL of Piggy, and never an email address. A subscription ends with its session.
- A browser says where its push service is, so somebody with a session could make Piggy send requests to other addresses. They have to use HTTPS, except on localhost, redirects are not followed, the answer goes to nobody, and there are at most ten.
- Uploaded files are served with their sniffed type, `nosniff`, and never as HTML or SVG.
- The data directory is `0700` and the database `0600`. A lock on `piggy.lock` keeps a second Piggy out. It would take posts that the first one is still sending for interrupted ones, and delete its unfinished uploads.

## Pull requests

| # | Scope | Needs |
|---|---|---|
| 1 | Foundation: workspace, server, SQLite, sign-in, embedded web shell, PWA, CI, this plan | |
| 2 | `crates/rules`: catalog, counting, validation, WASM build | |
| 3 | Local-first: sync, media, drafts, basic composer | 1 |
| 4 | Channels and publishing: Buffer, Postiz, per-channel tabs, counters, settings, scheduling | 2, 3 |
| 5 | AI: providers, buttons, per-edit review, alt text | 3 |
| 6 | MCP server, deployment guide, terms, measured resource use | 2, 3 |

Second round: Piggy publishes to some networks by itself, so that Buffer and Postiz are optional.

| # | Scope |
|---|---|
| 1 | Server: direct accounts, the timer, Mastodon |
| 2 | Web app: connect, refresh and remove direct accounts, texts that do not take Buffer or Postiz for granted, a fake Mastodon for the end-to-end tests, guides |
| 3 | Bluesky |
| 4 | Telegram |
| 5 | Discord |
| 6 | Dev.to and WordPress, which take articles |

After that: manual channels.

Out of scope for now: analytics, a content calendar, multiple users, Docker (the CLIs need the owner's sign-in), and AI providers other than Claude and Codex.
