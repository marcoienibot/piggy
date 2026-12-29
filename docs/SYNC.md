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
| `post` | `segments`: list of `{ id, text, media_ids }`<br>`copies`: list of `{ id, of, text }`, where `of` is the segment or image that the text belongs to<br>`deleted_at`: Unix seconds or `null` |
| `media` | `mime`, `size`, `width`, `height` (`null` when unknown), `alt_text` |

## Mutations

| Type | Fields | Effect |
|---|---|---|
| `save_post` | `post`, `base`, `segments`, `alt_texts`, `drop_copies`, `add_copies` | Creates the post, or merges `segments` into it. `base` is the segments the edit started from. Brings a deleted post back. `alt_texts` is what the user saw as the alt texts of the images that the edit removes, by id. `drop_copies` are ids of copies the user is done with. `add_copies` are copies that the server may have lost. |
| `delete_post` | `post`, `segments`, `alt_texts`, `copies` | Marks the post as deleted. `segments`, `alt_texts` and `copies` (ids) are what the user saw. If the post has another text, file, alt text or copy by now, the server refuses, so that nobody deletes what they never saw. |
| `save_alt_text` | `media`, `post`, `base`, `text` | Merges the alt text. `post` gets the copy if there is a conflict. Brings a deleted post back. Refused if the image was removed from the post. |

The outbox stores mutations exactly as they are sent, and an old version of the app may have written
them months ago. So never change what a type means: add a new type or an optional field.

## Merging

Only the server merges. It compares both texts with the base, word by word.

- Different words changed: both changes are kept.
- The same words changed: the server's text stays as it is, and the whole other text is added to
  `copies` of the post. The user can put it back or discard it. If the same browser goes on editing
  the losing text, the copy is replaced by one with the new text and a new id.
- Texts that both sides added at the same place count as the same words.
- A copy that is made again gets a new id. So discarding the old one does not discard it.
- Segments and media are merged by id. A segment that one side removed goes away, unless the other side
  edited it: an edit wins over a removal. The same goes for an image whose alt text changed. If both sides changed the order, the later one wins.

A browser with unsent changes keeps showing its own version. It takes over the server's version when
nothing is waiting for that row any more.

All tabs share IndexedDB. One of them, the one the user looked at last, does the sending and receiving.

## Push

`{ "mutations": [ … ] }` → `{ "results": [ { "id", "error" } ], "rows": [ … ] }`

- Mutations are applied in order, in one transaction. A refused one does not stop the others.
- `error` is `null`, or a sentence for the user. It means the change was refused, or was applied
  without a part that the sentence names. Either way it is final and leaves the outbox. The browser
  shows it until the user dismisses it.
- `rows` is the state of every row that the mutations name, so that the browser can drop its own version at
  once. It does not move the cursor.
- The server remembers the ids and answers for good, at about 50 bytes each. Sending a mutation again changes
  nothing and gives the same answer, no matter how much later. That is why a mutation is never edited after the
  first attempt to send it: later edits go into a new one.

## Pull and events

`GET /api/sync/pull?since=<seq>&idle=<bool>` → `{ "rows": [ … ], "seq" }`

`rows` are the rows that changed after `since`, oldest first, one page at a time. `seq` is the new
cursor. The browser asks again until `rows` is empty.

An empty page with a `seq` lower than one that the browser knows, from any answer, means that the server lost
changes, for example because a backup was restored. The browser then starts over from 0. It first sends what
the server had once more: every draft as a `save_post` with an empty `base`, its alt texts, and the files that
the server no longer has. So missing drafts are created, and texts that differ become copies. What was removed
after the backup was made comes back. What was waiting in the outbox follows after that. To notice the loss in
time, the browser pulls before it pushes or uploads anything after every interruption. It cannot notice it
once the server has made as many changes again.

`GET /api/sync/events` streams the latest seq: once on connecting and after every change. So a browser that
missed some only has to compare the number with its cursor.

## Media

`PUT /api/media/<id>` with the bytes as body → the new `media` row. Sending it again changes nothing. A new
file waits in the outbox as an `upload`, which never goes through push. Until it is done, posts are sent
without the file, and a second `save_post` adds it. So words never wait for a video, and the server never
has a post with a missing file. A draft that is deleted before its file was uploaded is sent without the file.

## What the server may forget

`idle=true` in a pull means "nothing is waiting in my outbox, and I offer no Undo that could bring files back".
The server then notes `since` for that session.
The lowest number of all sessions is the **horizon**: every signed-in browser has seen all changes up to
there, and none has unsent changes from before. Older than the horizon, the server deletes:

- files that no post uses,
- posts that were deleted more than 30 days ago.

This happens at most once a day, after a pull of a browser that had everything already. The deletions are changes
too, so they could hide from a browser that a backup was restored.

So an offline browser holds the cleanup back until it returns, or until its session expires after 90 days
without contact. If it still comes back after that with a change that uses a deleted file, the post is saved
without the file and the user is told.

## Adding an entity

1. A table in a new migration.
2. A variant of `Entity` in `crates/server/src/sync.rs`, and how to read its row.
3. Variants of `Change`, and how to apply them. Call `touch` for every row that changes.
4. Its type in `web/src/sync/db.ts`, and functions that change it in `mutations.ts`. IndexedDB needs no new
   version: it stores all entities in one table, including those that a version of the app does not know yet.

Server code changes rows with `sync::apply`, the function behind `POST /api/sync/push`. For anything that is not a
`Change`, use `App::write`: a transaction that wakes the browsers when it is done.
