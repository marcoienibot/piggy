# Sync

How a change travels between the browsers and the server. The server puts all changes in one order.
A browser shows its own copy, works offline, and catches up later.

```
 page ── edit ──▶ IndexedDB ── outbox ──▶ POST /api/sync/push ──▶ SQLite
   ▲                  ▲                                             │
   └──── reads ───────┴──── GET /api/sync/pull?since=<seq> ◀────────┤
                                  ▲                                 │
                                  └──── GET /api/sync/events ◀──────┘  "there is something new"
```

## Words

- **Row**: one synced thing, named by `entity` and `id`. On the wire:
  `{ "entity": "post", "id": "<uuid>", "seq": 12, "data": { … } }`. `data` is `null` when the row is gone.
- **Seq**: the number the server gives to a change. A row keeps only its latest one.
- **Mutation**: a change on its way to the server: `{ "id": "<uuid>", "type": "save_post", … }`.
- **Cursor**: the seq up to which a browser has stored everything.

## Rows

| Entity | `data` |
|---|---|
| `post` | `segments`: list of `{ id, text, media_ids }`. A draft that starts empty in the editor has one with the id of the post, so that the editor and a channel that is chosen before the first word mean the same one.<br>`copies`: list of `{ id, of, text }`, where `of` is the segment or image that the text belongs to<br>`channels`: ids of the selected channels<br>`variants`: `{ segments, settings, reminder }` by channel id, only for channels that differ. `segments` is `null` for the shared text, and otherwise has segments with ids of their own. `reminder` is `null` for the default of the channel.<br>`origin`: the name of the first agent that worked on the post, or `null`<br>`edited_at`: when the user or an agent last changed the text, the files, the channels, the settings or an alt text, or `null` if that was before Piggy kept it. Browsers show when the post was created then, which is in its `id`. An edit counts from the moment it arrives, also if it was made offline, or is sent again after a backup was restored. To publish, to delete or to bring back a post is no edit, and what the AI writes is none.<br>`deleted_at`: Unix seconds or `null` |
| `media` | `mime`, `size`, `width`, `height` (`null` when unknown), `alt_text`<br>`alt_source`: who wrote the alt text, `none`, `ai` or `user`, or `pending` while the AI is writing it. What an agent wrote counts as `user`.<br>`alt_problem`: why the AI wrote none, or `null` |
| `channel` | Where to publish, and what Buffer, Postiz or the network say about it. The fields are in `crates/server/src/channel.rs`. `service` is `buffer`, `postiz`, or `direct` if Piggy publishes there by itself. A `direct` one whose `reminders` are `always` is a [manual channel](#manual-channels). `platform` is the network. `state` is `ready`, `reconnect` or `gone`: a channel that the service does not have any more, or a direct account that the user removed, stays as a row. `defaults` are the settings of the last post that was handed over. |
| `delivery` | What became of a post on a channel. There is one for each pair, and a retry uses it again.<br>`post`, `channel`, `state`, `requested_at`, `due_at` (`null` to publish now), `published_at`, `url`, `reminder`, `canceling`<br>`request`: the id of the `publish` or `reschedule` that it is about<br>`error`: a sentence for the user, in any state<br>`retry_at`: when the limit of the service ends<br>`check_at`: when Piggy asks the service about it again, or `null` if it only does that when the user wants to know. For a `pending` one: when Piggy sends it, or `null` if it goes on at once. For a `scheduled` or `published` post this can be old, because a change of it alone gets no new seq.<br>`remote_id`: the post at the service, which browsers only keep for `restore_delivery`<br>`parts`: the id of each post that is out, on a direct account. If a `published` thread has fewer than `content`, the rest is missing, or Piggy still looks for it.<br>`key`: what a network recognizes the post by. Browsers have none for a `publish` that no server has answered.<br>`draft`: the draft at the network that becomes the post, on Dev.to and WordPress, or `null`. `{ id, url, content }`, where `url` can be `null`, and `content` is what is in the draft if that is not the `content` of the delivery<br>`doubt`: an earlier attempt that may have arrived, or `null`. Browsers only keep it for `restore_delivery` too.<br>`content`: `segments` as `{ id, text, media: [{ id, alt_text }] }` and `settings`, exactly as they were handed over<br>`texts_with_names`: the text of each of these segments as the user wrote it, if there are names from the address book in them. Otherwise `null`, or missing in a browser |
| `ai_action` | What the user changed about an AI button, all optional: `label`, `prompt`, `model`, `position`, `removed`. The web app has the default buttons. |
| `ai_settings` | What the user chose, all optional: `model`, `describe_images`. There is one row, with an id of zeros. |
| `posting_times` | `times`: when the user usually posts. By the time on the clock, like `09:00`, the days of the week from 1 for Monday to 7 for Sunday. They count in the time zone of the device that looks at them. There is one row, with an id of zeros and a 1 at the end: browsers often name a row by its id alone, so no two rows can have the same. |
| `person` | Somebody in the address book: `name`, and `texts`, which has what to write instead of `@{name}`, by network. A network without a text gets the name. The ids of the networks come from `network` in `crates/rules`. |
| `group` | Accounts that belong together: `name`, and `channels`, the ids of the channels. A channel can be in several groups or in none. One that is `gone` stays in its groups, because it has the same id when it is back. |

Browsers never change channels and deliveries themselves. All times are Unix seconds.

## Mutations

| Type | Fields | Effect |
|---|---|---|
| `save_post` | `post`, `base`, `segments`, `alt_texts`, `drop_copies`, `add_copies` | Creates the post, or merges `segments` into it. `base` is the segments the edit started from. Brings a deleted post back. `alt_texts` is what the user saw as the alt texts of the images that the edit removes, by id. `drop_copies` are ids of copies the user is done with. `add_copies` are copies that the server may have lost, or that the user brings back. `origin` is optional: the server may have lost that too, or the post is a copy of one that has it. It only counts if the post has none. |
| `delete_post` | `post`, `segments`, `variants`, `alt_texts`, `copies` | Marks the post as deleted. `segments`, `variants` (the segments of single channels, by channel id), `alt_texts` and `copies` (ids) are what the user saw. If the post has another text, file, alt text or copy by now, the server refuses, so that nobody deletes what they never saw. |
| `save_alt_text` | `media`, `post`, `base`, `text`, `by_ai` | Merges the alt text. `post` gets the copy if there is a conflict. Brings a deleted post back. Refused if the image was removed from the post. With `by_ai`, it only puts a text of the AI back that the server may have lost. |
| `save_channels` | `post`, `add`, `remove` | Selects channels, or takes them away. Brings a deleted post back. |
| `save_variant` | `post`, `channel`, `base`, `segments`, `alt_texts` | The text of one channel, merged like a `save_post`. `null` is the shared text. |
| `save_settings` | `post`, `channel`, `settings`, `reminder` | The settings of one channel. Only what changed: the last write wins for each key, and `null` removes one. Without the field `reminder`, that stays as it is. |
| `publish` | `post`, `at`, `requested_at`, `deliveries` | Publishes the post, now or `at` a time. `requested_at` is the clock of the device in milliseconds. `deliveries` is what the user saw for each channel: `{ channel, segments, settings, reminder }`, and `texts_with_names` as in a `delivery`. See [Publishing](#publishing). |
| `unschedule` | `post`, `deliveries` | Takes the post back, unless a service publishes it within a minute. `deliveries` is what the user saw: a list of `{ channel, request }`. |
| `reschedule` | `post`, `at`, `requested_at`, `deliveries` | Gives a post that waits on direct accounts another time, or publishes it now, without taking it back. `at` and `requested_at` are as in `publish`, and `deliveries` as in `unschedule`. See [Direct accounts](#direct-accounts). |
| `resolve_delivery` | `post`, `channel`, `request`, `published`, `url`, `requested_at` | The user looked at the service themselves, because Piggy does not know what became of the post, or they published it by hand. Refused if Piggy knows, or if the post is there but not due yet. `url` is where the post is, if the user says so, and only an address with `http` or `https` is taken. `requested_at` is as in `publish`. Both can be missing. |
| `restore_delivery` | `delivery` | What a browser knows about a delivery that the server may have lost: its `data` with its `id`. |
| `save_ai_action` | `action`, and any field of the row | Changes those fields. The last change of a field wins. |
| `reset_ai_action` | `action` | Removes the row: a default button is what it was, another one is gone. |
| `save_ai_settings` | Any field of the row | Changes those fields. The last change of a field wins. |
| `save_posting_times` | `add`, `remove` | Both are like `times` of the row, and name only the days that the user changed, or all seven to remove a time. So changes of two devices are both kept. `remove` comes first. Refused if a time or a day does not exist, or if there would be more than 50 times. |
| `save_person` | `person`, `name`, `texts`, `is_new` | Changes somebody in the address book. Only what changed: the last write wins for the name and for each text, and `null` removes one. With `is_new`, which is optional, it has everything, and also adds them. Without it, it is refused if the person was removed. Also refused if somebody else has the name. |
| `delete_person` | `person` | Removes the row. From then on, their name goes out as it is in the texts, such as `@{Alice Rossi}`. |
| `save_group` | `group`, `name`, `add`, `remove`, `is_new` | Changes a group of channels. Only what changed: the last write wins for the name, and `add` and `remove` name channels, so that two devices can change different ones. With `is_new`, which is optional, it has everything, and also adds the group. Without it, it is refused if the group was removed. Also refused if another group has the name. |
| `delete_group` | `group` | Removes the row, and changes no channel and no post. |

If the post was published again or got another time since the user saw it, `request` is another one, and `unschedule`,
`reschedule` and `resolve_delivery` are refused. So of two devices that change the time at once, the first one counts, and
the user of the other one is told. If the user saw a new time that has no answer yet, the server may have refused it. So
all three then also name the requests from before it, as `earlier`, and are about any of them.

`save_post`, `save_variant` and `save_settings` also work while the post is scheduled. What goes out is the
`content` of the delivery. `delete_post` is refused until everything is published or taken back.

The outbox stores mutations exactly as they are sent, and an old version of the app may have written
them months ago. So never change what a type means: add a new type or an optional field.

## Merging

Only the server merges. It compares both texts with the base, word by word.

- Different words changed: both changes are kept.
- The same words changed: the server's text stays as it is, and the whole other text is added to
  `copies` of the post. The user can put it back or discard it. If the same browser goes on editing
  the losing text, the copy is replaced by one with the new text and a new id.
- Texts that both sides added at the same place count as the same words.
- `@{Alice Rossi}` is one word. Otherwise two edits of a name could make it the name of a third person.
- A copy that is made again gets a new id. So discarding the old one does not discard it.
- Segments and media are merged by id. A segment that one side removed goes away, unless the other side
  edited it: an edit wins over a removal. The same goes for an image whose alt text changed. If both sides changed the order, the later one wins.

- If two browsers give a channel its own text at the same time, the server's stays, and the other one becomes
  a copy, without its images and videos, which the `error` says. Going back to the shared text loses against an edit that the user did not see.

Only texts of the user are merged. An alt text of the AI is replaced by any text of the user, whatever that one
started from, and never becomes a copy. It also does not keep an image or a post from being deleted. The AI
writes only while `alt_source` is `pending`, so it cannot replace what the user wrote while it was working.

A browser with unsent changes keeps showing its own version. It takes over the server's version when
nothing is waiting for that row any more.

All tabs share IndexedDB. One of them, the one the user looked at last, does the sending and receiving.

## Push

`{ "mutations": [ … ], "now": <ms> }` → `{ "results": [ { "id", "error" } ], "rows": [ … ] }`

- Mutations are applied in order, in one transaction. A refused one does not stop the others.
- `error` is `null`, or a sentence for the user. It means the change was refused, or was applied
  without a part that the sentence names. Either way it is final and leaves the outbox. The browser
  shows it until the user dismisses it.
- `rows` is the state of every row that the mutations name or change, so that the browser can drop its own
  version at once. That includes all deliveries of the post. It does not move the cursor.
- A mutation has `"resent": true` if the browser sent it before and got no answer. If the server does not remember it, it
  never arrived, or a backup was restored since.
- `now` is the clock of the device. It may be wrong, but together with `requested_at` it tells how old a
  `publish` is.
- The server remembers the ids and answers for good, at about 50 bytes each. Sending a mutation again changes
  nothing and gives the same answer, no matter how much later. That is why a mutation is never edited after the
  first attempt to send it: later edits go into a new one.

## Pull and events

`GET /api/sync/pull?since=<seq>&idle=<bool>` → `{ "rows": [ … ], "seq" }`

`rows` are the rows that changed after `since`, oldest first, one page at a time. `seq` is the new
cursor. The browser asks again until `rows` is empty.

An empty page with a `seq` lower than one that the browser knows, from any answer, means that the server lost
changes, for example because a backup was restored. The browser then starts over from 0. It first sends what
the server had once more: every draft as a `save_post` with an empty `base`, its alt texts, the files that
the server no longer has, every delivery as a `restore_delivery`, the AI buttons and settings, the posting times,
the address book, and the groups. So missing drafts are created, and texts that differ become copies. What was removed after the
backup was made comes back, also an alt text that the user cleared. What was waiting in the outbox follows after
that. To notice the loss in time, the browser pulls before it pushes or uploads anything after every interruption. It
cannot notice it once the server has made as many changes again.

`GET /api/sync/events` streams the latest seq: once on connecting and after every change. So a browser that
missed some only has to compare the number with its cursor. After a new password, the streams of
all other browsers end, and they ask what became of their session.

## Publishing

| State | The post on this channel |
|---|---|
| `pending` | waits for Piggy to send it. On a direct account, that is when it is due. |
| `submitting` | is being sent. Stored before the request leaves. |
| `scheduled` | is at the service, which publishes it when it is due. Never on a direct account. |
| `published` | is online, or the service reminded the user to publish it. |
| `failed` | was certainly not published. |
| `unknown` | may have reached the service. On a manual channel, it is due, and waits for the user. |
| `canceled` | was taken back by the user. |

`publish` works on each channel by itself. It is refused, with an `error`, where the post is on its way, published
or `unknown` already, or where the channel was taken out of the post. Everywhere else it makes a delivery. That is
`failed` at once, with the reason, if

- it is too late: `at` has passed, for a direct account by more than 15 minutes, or it is for now and older than
  15 minutes,
- the server has something else for this channel than what the user saw: another text, also because of the address
  book, or another order, alt text of the user, setting or kind of reminder,
- the channel is not ready, or the post breaks a rule of `crates/rules`.

If the `publish` is `resent`, it is `unknown` in these cases, until Piggy has looked whether it is there already.

Otherwise it is `pending`, and `crates/server/src/publisher.rs` takes over:

- If it is for later on a direct account, it waits until the post is due, see [below](#direct-accounts).
- It uploads the files, which can happen twice without harm. Then it stores `submitting`, and only then sends the
  request that creates the post. It sends it once.
- If the service certainly did not take the post, the delivery is `failed`. If nobody knows, it is `unknown`, and
  Piggy looks for the post on that channel. An error that the service does not explain counts as "nobody knows".
  - A single post with the same text and time is the one, and the delivery is `scheduled`. That does not count for a
    thread, because only its first text can be compared.
  - If nothing is like it, the delivery is `failed`, and a retry looks again before it sends anything.
  - In every other case the user has to look, and answers with `resolve_delivery`. That is so if a post has only the
    same text or the same time, if there are two of them, if there is no text to compare, or if the service lists only a
    part of its posts. It is also so if another delivery on the channel may have sent the same text at about the same
    time, and Piggy does not know the id of that one either. If they say that it is not there, the delivery is `failed`.
    A retry looks again if Piggy had not finished looking.
  - While another post with the same text is being sent to the channel, the two can be mixed up, so Piggy looks again a
    minute later.
- While an earlier attempt may be at the service, and Piggy has not looked for it yet, the delivery is about that one. If
  Piggy cannot look for it, or the user takes the post back, the delivery is `unknown` until it is clear what became of the
  attempt.
- To take back a post that the service has, it stores `canceling`, asks whether the post is still waiting, and
  deletes it there. If a deletion gets no clear answer, it asks again. If that does not work either, the delivery is
  `unknown` and stays `canceling`: Piggy asks again after a minute, and goes on from there.
- It asks what became of posts 20 seconds, 2 minutes, 10 minutes and 1 hour after they were due, while a browser
  is open, and when the user wants to know: `POST /api/deliveries/check`. When the first browser is there after a start,
  it asks once about everything that is `scheduled`, because the database could be a backup. If a channel was gone and is
  there again, it asks once about the posts of that channel. The only other timers are for the posts of direct accounts,
  and for `unknown` posts: 30 seconds after the request, and then less and less often while the service cannot be reached.
- A post that Postiz reports an error for can be online all the same. It is `published` if it has an address, and
  `unknown` if Postiz does not say what is wrong, if it says that the channel needs to be reconnected, or if the post was
  for several communities or a story of several files, which Postiz publishes one after the other.
- Postiz calls a thread published as soon as its first post is online. So Piggy goes on asking about a `published`
  thread at the times above, and stores in `error` if a reply failed. It stays `published`, because sending it again would
  repeat the first post.

### Direct accounts

Piggy holds these posts itself, so some things are simpler, and some are up to Piggy:

- A post for later stays `pending`, and `check_at` is its time. `unschedule` cancels it at once, until the moment in
  which it becomes `submitting`. Only if Piggy has not looked yet for an earlier attempt in `doubt`, it does that first.
- `reschedule` changes the time of a post that is `pending`. Its `content`, `key`, `draft` and `doubt` stay, whatever has
  changed in the post or the address book since. The `request` is a new one. So whatever Piggy prepares for the old time
  at that moment stops, and a browser that knows the new time counts as the later one after a backup was restored. If one
  of its `deliveries` is not `pending` any more, or has another `request`, or if the post is also on its way on a channel
  that is not among them, none of them gets the new time. If the new time has passed by more than 15 minutes, the post is
  `failed`, as with a `publish`, and does not go out at the old time. A later `reschedule` is then refused, also if both
  arrive together, and the user has to schedule the post again. If `at` is `null`, the post goes out now, as with such a
  `publish`, and no clock of a device counts.
- Until the server has a `reschedule`, the old time counts. If the post goes out before, the `reschedule` is refused. The
  browser shows the new time at once, and that the server has not confirmed it yet, because only the answer can be
  missing. If a `publish` in the outbox has all of these deliveries, and was not sent, it only gets the new time there, and
  a new id, unless another `reschedule` names it. A `reschedule` takes the place of an earlier one that the user saw and
  that was not sent, and names the requests from before it.
- Buffer and Postiz hold their posts themselves, and would have to delete them and get them again. So the web app only
  offers another time if Piggy itself has the post for all channels on which it is not out yet.
- If an earlier attempt may have arrived, Piggy looks for it at once, while the user is there. If it is not there, the
  post waits for its time. The attempt stays in `doubt` with `was_looked_for`, and Piggy looks once more right before it
  sends the post, because a slow server can have published the attempt since. If the user takes the post back
  before that, the attempt stays in `doubt` for the next `publish`. A newer doubt takes its place.
- While one is waiting, Piggy sleeps for at most a minute, because its timers stand still while the computer sleeps.
- If it is late, it still goes out up to 15 minutes after its time, or after `requested_at` if it is for now. Later than
  that it is `failed`. Only the start has to be in time: after a long upload, it still goes out up to an hour late. The
  upload ends by then. On Telegram and Discord, it is a part of the request that publishes, so no post of a thread starts
  later.
- After the upload, while the post is still `pending`, Piggy asks the network what else it has to know. On Bluesky, that is
  who the accounts are that the post mentions, and whether the session works. If not, Piggy gets another one. If a part of a
  post could be out before the network refuses the rest, Piggy asks whether the login works and may send everything. That is
  so for an album and for a thread with files on Telegram, and for every post on Discord, where Piggy could not look for it
  without the right to read the channel. Before each request that publishes, Piggy looks whether the account still has the
  same login.
- If the network certainly did not publish it, and the reason passes, it is `pending` again. `error` says why, and
  `check_at` is a minute later, or when the limit of the network ends. If that is too late, it is `failed`. A retry
  uploads the files again, except on Dev.to and WordPress, where the first upload can still be used. On WordPress, Piggy
  asks first whether the files are still there.
- With a clear answer it is `published` at once, with its `url`. Without one it is `unknown`, and Piggy looks for it among
  the posts of the account. If it is there, with the same content warning and as many files, it is `published`. If another
  application has written that one, the user has to look, because they can have connected the account with a new one since.
  While another post is going out on the account, the two can be mixed up, so Piggy looks again a minute later.
- On Bluesky, Piggy chooses the key of each post, made from the id of the `post` and the place in the thread. So it is the
  same for every attempt, from every device, and after a backup was restored. Piggy asks for exactly these, and compares
  nothing: at once if the answer got lost, and later if that does not work either. It does not wait for another post that is
  going out on the account. A thread goes out as a whole. If one of its posts is there, it is `published` with all `parts`,
  and only if the server says that none of them exists, it is `failed`. An answer to the post itself only counts if it names
  all of these keys, or if it is an error in the way that Bluesky writes them. Everything else is `unknown`.
- Bluesky refuses a second post with the same key whatever is in it. So only one version of a post can ever be online, also
  if an earlier one arrives after Piggy has looked for it, or if Piggy has forgotten that one. Each post says in the digits
  after its milliseconds which version it is. Piggy asks once for each key of the longer one of this version and the one in
  `doubt`, and the first post that is there decides. If that is from the one in `doubt`, the delivery is about that one
  again, and `error` says so. If it is from neither, only the user can tell which version it is, and `url` is where to look.
  If they say that it was published, `error` says that it is not the version that they see. If they want this one, they have
  to delete all posts of the other one there first. If they say that nothing is there, the longer one of the two stays in
  `doubt`, because they can have deleted only a part of it. Who could reply to those posts stays on Bluesky, and changes
  together with the posts of the next version.
- If the session on Bluesky ends right before the post goes out, the delivery is `pending` again. Piggy only needs the app
  password when a session cannot be renewed. If it logs in with that and gets no answer, `check_at` is 5 minutes later,
  because Bluesky counts the logins.
- Telegram does not let Piggy look for posts. There, an `unknown` post has no `check_at`: only the user can find out, and
  answers with `resolve_delivery`. If they say that it is not there, a retry sends it at once. They are asked once: their
  answer clears the `doubt` about the attempt, and a check does not change the question. In all cases below in which Piggy
  would look for a post, it is `unknown` in this way, too.
- On Discord, Piggy looks among the messages that the bot wrote in the channel at that time. It never takes one for
  this post whose files have other names. If too many others are there, it stops after 1,000 messages, and the user has to
  look.
- Only two things say that Telegram or Discord certainly published nothing: an error that they explain themselves, and a
  connection that ended before Piggy had read the last byte of the files. Their servers begin when they have the whole
  request. For an album on Telegram, the errors do not say that, because they are the same if some of the messages are out.
- A group on Telegram gets another id when it becomes a supergroup. Its channel keeps the first one in `remote_id`, and the
  database has the other one next to it, so the channel stays the same with both.
- On Dev.to and WordPress, the post is a draft at the network first. Piggy makes it after the uploads, while the delivery
  is still `pending`, and stores it as `draft`, also if the user has taken the post back in the meantime. The one request
  after `submitting` publishes the draft with this id. Before each request that changes something there, and before each
  upload, Piggy looks whether the post is still `pending`: the user can take it back and publish the draft at the network.
  - If that gets no clear answer, Piggy asks for this id, so it does not wait for another post that is going out. If the
    article is public, the delivery is `published`. If it is still a draft, it is `failed`. In every other case the user
    has to look, for example if somebody planned it for later there. If they say that it is not there, Piggy forgets the
    draft.
  - If the draft is gone, or in the trash of WordPress, Piggy forgets it, and a retry makes another one. A restored backup
    does not know that other one. So if there is a doubt whether something was sent, Piggy goes on looking as if it had
    never known an id.
  - A retry keeps the `draft`, also with other content. It looks first whether the article is public already. Then the
    delivery gets the content of the draft, because that is what is online. If not, Piggy changes the draft and publishes
    it.
  - A public article only counts if it has the title, the text and the number of files that Piggy expects there. If it has
    those of the retry, the delivery is about that one. If it has other ones, for example because the user changed the
    draft there, or because a backup does not know the last try, the delivery is `unknown`, and `url` is where to look.
    From there it goes on as with another version on Bluesky, only that the network would take both.
  - If a browser brings back a retry, nobody knows whether that still got into the draft. So what was in the draft before
    goes into `doubt`, and the version that is online decides.
  - The draft has a mark with the `key` until it is published. If Piggy does not know the id, it looks for the mark. If
    there is no draft with it, it looks for an article with the same title, text and number of files, as on other
    networks.
- Elsewhere, the posts of a thread go out one by one, and `parts` has those that are out. If one fails, or if the account
  was removed or connected again in the meantime, the thread is `published`, and `error` says how much of it is missing. If
  the network only wants Piggy to wait, the thread waits up to a minute, or until Piggy is stopped. If nobody knows
  whether the next one arrived, Piggy looks for that one, also while no browser is open. It never sends the rest by
  itself. The user can copy the rest to a new draft, or leave the thread as it is. Both take the channel out of the
  `post`, which tells every device that nobody has to look at the thread any more. The app cannot always know whether the
  next one is there after all, so it asks the user to look before they publish the copy.
- Mastodon and Discord know a post by the `key` and its place in the thread, Mastodon for an hour and Discord for a few
  minutes. The key is the id of the `publish`. A new time keeps it, and so does a retry with the same content, so if the
  first attempt was only slow, the network answers with that one. If the user has deleted that one there, the retry is
  `failed`, and `error` says so.
- A removed account loses its login. Its posts stay `pending`, and are `failed` when they are due, unless the account is
  connected again.

### Manual channels

On these, the user publishes by hand. `POST /api/channels` with `{ "network": "linkedin", "name": "Acme" }` adds one and
answers with the id of the `channel`, and `DELETE /api/channels/<id>` removes it, so that its `state` is `gone`. For the
rest they are direct accounts without a login:

- A post for later stays `pending` until it is due. Then it is `unknown`, without an `error` and without a `check_at`, and
  Piggy does nothing more with it. That is never too late.
- `resolve_delivery` makes it `published`, with the `url` if there is one, and `published_at` is the time at which the user
  said so. That counts in every other state, too, because the post is there then. A browser knows that it is time before
  the server does if that was off, and the server can have refused the `publish`, or another device can have taken the
  post back. It also counts if `request` is the `key` of the delivery, so that another device can have moved the post.
- `unschedule` makes it `canceled` at once.
- Piggy never looks for such a post, so it has no `doubt`. After a backup was restored, one that is due waits for the user
  again, unless a browser says that it is `published` or `canceled`.
- An older browser shows one that is due as a post of which Piggy does not know whether it was published. Its question has
  the same answers.

### Restored backups

After a backup was restored, two things keep Piggy from publishing something twice:

- `restore_delivery` brings a delivery back, unless the server remembers its `request`. What was published stays
  published, and what has a `remote_id` stays as it was, and Piggy asks the service about it. Everything else that was on
  its way becomes `unknown`, and Piggy looks for it. If the server has another delivery there that is on its way itself,
  that one stays, and Piggy looks for the lost one before it sends anything there again.
- A `publish` that is `resent` and that the server does not remember is only sent after a look whether it is there
  already. If Piggy cannot look there, it asks the user, unless the user pressed the button after the server had started.
  Then no earlier server can have had it. To know that, the server compares how long it has been running with how long the
  device had the request (`now` − `requested_at`), and leaves a margin of ten minutes. It does not use its own clock. This
  relies on one thing: the time that the request is on its way, and what somebody sets back the clock of the device by in
  between, must stay below ten minutes together. The same goes for a `reschedule` for now, or whose time has passed. The
  browser sends that one again with the same id, because later changes can name it.
- If such a `reschedule` is refused now, the post can be out all the same. If it still has the same `request` or `key`, its
  time becomes the one of the attempt that Piggy looks for. If there are several, the earliest one counts, because Piggy
  looks for posts from then on. If the delivery is `failed` or `canceled`, nobody looks before the next `publish`, and no
  agent can change the post until then. So that is only so if the user asked before the server had started, as above.

Nobody but Piggy has a post that a direct account is to get later, so no service can say that the user has taken it back
since. So for direct accounts, a browser also sends deliveries that are `failed` or `canceled`, and the latest that anybody
knows counts:

- The delivery with the later `requested_at` replaces the other one. So the server gives each request a later one than the
  request before it on that channel. If two are from the same second all the same, the ids of the requests decide. If both
  are about the same request, `published` comes last, and `pending` first.
- What is `submitting` or `published` on the server stays. Only the beginning of a thread that is `published` gives way
  to the same one with more `parts`.
- One with an earlier `requested_at` that may be out does not replace a `failed` or `canceled` one. It becomes the `doubt`,
  so Piggy looks for it before it sends anything there again. But if some of its posts are certainly out, or there is
  another `doubt` for which Piggy has not looked yet, it replaces the other one, and Piggy looks at once.
- If both are about the same request, the one with more `parts` counts.
- A `publish` that no server has answered may never have arrived. So it does not replace what can still go out, and Piggy
  only looks for it, also if it is for later: the server may have refused it, or another device may have taken it back.
- A `pending` one that is not due cannot be anywhere, and stays `pending` after a start and after a `restore_delivery`. If
  the backup does not have its account, it is `failed`, and `error` says to add the account again. What was `failed` or
  `canceled` comes back without the account too.
- A thread of which some posts are out is `published`, and Piggy looks for the next one.
- A `doubt` stays, whether the server or the browser has it. If Piggy has looked for it already, or there is none, and a
  later delivery replaces one that is `unknown` or `submitting`, that one becomes the `doubt`: the restored server can have
  sent it at the old time. If the later one is `failed` or `canceled`, Piggy only looks when the post is published again.

Everything that a stop interrupted could have arrived, and the database could be a backup. So at a start,
`submitting` becomes `unknown`, and a `pending` post that is due is only sent after a look whether it is there already.
Every change before a browser pulls could hide from it that a backup was restored. What is left of that: a backup from the
moment in which Piggy sent a post, deliveries that are `pending`, `unknown` or `canceling` in the backup, with which Piggy
goes on at once, `scheduled` ones that are not at the service any more, posts for direct accounts that are due before the
browser that knows better is there, and two requests for a direct account from two devices, if one was offline: the clocks
say which one is later, and not the order in which they arrived. Also, Piggy forgets an attempt if more of them may be out
than the one that a delivery has a place for. The same goes for a `reschedule` that got no answer, if another device has
published another text since, or if the backup does not have the account. And if two of them got no answer, and the post
went out at the later time, Piggy does not find it on Discord if the bot has written a lot there since.

Agents write drafts through [MCP](MCP.md), with the same merge as `save_post` and the others. Their changes count too, so
after a backup was restored, all browsers should be opened before an agent writes anything.

Server code can ask `delivery::preview` what a channel would get, and what is wrong with it, without any request.

## Media

`PUT /api/media/<id>` with the bytes as body → the new `media` row. Sending it again changes nothing. A new
file waits in the outbox as an `upload`, which never goes through push. Until it is done, posts are sent
without the file, and a second `save_post` adds it. So words never wait for a video, and the server never
has a post with a missing file. A `publish` waits for its files, and so does everything that would change what it is about:
later changes of the post and of the address book, and what is published after a change of the address book. A draft that
is deleted before its file was uploaded is sent without the file.

A copy of a post uses the same files, so both have the same alt texts. If one changes in the copy while the `publish` of
the post waits for a file, the server refuses that `publish`, because the user saw another one. Only a file that waits
for its upload belongs to a single post, because the changes that add it do. So the copy gets a file of its own then.

An image that arrives starts as `pending` if the AI is to describe it. The browser adds `?describe=false` if
the image has an alt text already, which can only follow after the image. An upload waits for any
`save_ai_settings` in the outbox, because that says whether the AI may see the image, and which one. The AI
starts four seconds later, because the post that has the image follows it, and its text helps the AI. A
`save_ai_settings` that turns the descriptions off takes back everything that is `pending`, except what the
user asked for with the button.

A post does not wait for the AI, and what goes out is what the user saw. So a `publish` also ends the work of the AI
on the images of the post:

- An alt text that the AI wrote after the user pressed the button is no reason to refuse the `publish`. It does not go
  out, and the image gets the one back that does. The browser ignores it too while the `publish` waits in the outbox.
- What is still `pending` ends with an `alt_problem`. A run that has started already cannot store its text any more.
- While the post is on its way, the server refuses a request for another alt text, and does not describe an image that
  arrives late or that comes back after a backup was restored. That goes for images of published posts too, unless the
  user asks.
- A `restore_delivery` of a post that is on its way does the same to its images, because the backup can have an alt text
  that did not go out.

## What the server may forget

`idle=true` in a pull means "nothing is waiting in my outbox, and I offer no Undo that could bring files back".
The server then notes `since` for that session.
The lowest number of all sessions is the **horizon**: every signed-in browser has seen all changes up to
there, and none has unsent changes from before. Older than the horizon, the server deletes:

- files that no post, text of a channel, or delivery uses, nor the draft or the attempt in doubt of a delivery,
- posts that were deleted more than 30 days ago, with their deliveries.

This happens at most once a day, after a pull of a browser that had everything already. The deletions are changes
too, so they could hide from a browser that a backup was restored.

So an offline browser holds the cleanup back until it returns, or until its session ends: after 90 days
without contact, or with a new password. If it still comes back after that with a change that uses a deleted
file, the post is saved without the file and the user is told.

## Adding an entity

1. A table in a new migration.
2. A variant of `Entity` in `crates/server/src/sync.rs`, and how to read its row.
3. Variants of `Change`, and how to apply them. Call `touch` for every row that changes.
4. Its type in `web/src/sync/db.ts`, and functions that change it in `mutations.ts`. IndexedDB needs no new
   version: it stores all entities in one table, including those that a version of the app does not know yet.

Server code changes rows with `sync::apply`, the function behind `POST /api/sync/push`. For anything that is not a
`Change`, use `App::write`: a transaction that wakes the browsers when it is done.
