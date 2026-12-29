-- segments and copies are JSON, see post.rs.
CREATE TABLE post (
    id TEXT PRIMARY KEY,
    segments TEXT NOT NULL,
    copies TEXT NOT NULL,
    deleted_at INTEGER
) STRICT;

-- The bytes are in the media directory, in a file named after the id.
CREATE TABLE media (
    id TEXT PRIMARY KEY,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    width INTEGER,
    height INTEGER,
    sha256 BLOB NOT NULL,
    alt_text TEXT NOT NULL DEFAULT '',
    -- 1 once a post has used this.
    used INTEGER NOT NULL DEFAULT 0,
    -- The latest seq when the cleanup first found that no post uses this.
    unused_seq INTEGER
) STRICT;

-- The latest change of every row, also of rows that are gone.
CREATE TABLE change (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    entity TEXT NOT NULL,
    row_id TEXT NOT NULL,
    UNIQUE (entity, row_id)
) STRICT;

-- The answers to mutations, for a browser that sends them again. Kept for good: a browser can come back
-- after any time.
CREATE TABLE mutation (
    id TEXT PRIMARY KEY,
    error TEXT
) STRICT, WITHOUT ROWID;

-- The browser has all changes up to here, and had nothing left to send when it got them.
ALTER TABLE session ADD COLUMN synced_seq INTEGER NOT NULL DEFAULT 0;
