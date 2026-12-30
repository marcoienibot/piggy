-- The accounts that Piggy publishes to by itself. Each one is a channel.
CREATE TABLE account (
    channel_id TEXT PRIMARY KEY REFERENCES channel (id),
    -- JSON, see services/direct.rs. It goes to the network, and never leaves the server in any other way.
    login TEXT NOT NULL,
    checked_at INTEGER NOT NULL,
    -- Why the last check failed, for the user.
    error TEXT
) STRICT, WITHOUT ROWID;

-- JSON list: the posts of a thread that a network has published so far, by the ids that it gave them.
ALTER TABLE delivery ADD COLUMN parts TEXT NOT NULL DEFAULT '[]';
-- What a network recognizes the post by. NULL, before there were direct accounts: the same as `request`.
ALTER TABLE delivery ADD COLUMN key TEXT;
