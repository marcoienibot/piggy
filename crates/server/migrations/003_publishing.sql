-- channels is a JSON list of ids, and variants a JSON object by channel id, see post.rs.
ALTER TABLE post ADD COLUMN channels TEXT NOT NULL DEFAULT '[]';
ALTER TABLE post ADD COLUMN variants TEXT NOT NULL DEFAULT '{}';

-- The account at a service. There is at most one for each.
CREATE TABLE connection (
    service TEXT PRIMARY KEY,
    -- Only for requests to the service. It never leaves the server in any other way.
    api_key TEXT NOT NULL,
    -- Of Postiz.
    url TEXT,
    account TEXT,
    checked_at INTEGER NOT NULL,
    -- Why the last check failed, for the user.
    error TEXT
) STRICT, WITHOUT ROWID;

-- Channels stay here when they are gone, because posts and deliveries name them.
CREATE TABLE channel (
    id TEXT PRIMARY KEY,
    service TEXT NOT NULL,
    remote_id TEXT NOT NULL,
    -- The organization that the channel belongs to at Buffer.
    organization TEXT,
    -- JSON, see channel.rs.
    data TEXT NOT NULL
) STRICT;

-- What became of a post on a channel. The unique index and the state are what keeps Piggy from publishing
-- anything twice.
CREATE TABLE delivery (
    id TEXT PRIMARY KEY,
    post_id TEXT NOT NULL,
    channel_id TEXT NOT NULL,
    -- The mutation that asked for it.
    request TEXT NOT NULL,
    state TEXT NOT NULL,
    requested_at INTEGER NOT NULL,
    -- NULL to publish now.
    due_at INTEGER,
    -- When the request that creates the post was about to leave.
    submitted_at INTEGER,
    published_at INTEGER,
    reminder INTEGER NOT NULL,
    canceling INTEGER NOT NULL,
    error TEXT,
    retry_at INTEGER,
    url TEXT,
    -- JSON: exactly what was handed over.
    content TEXT NOT NULL,
    -- The post at the service.
    remote_id TEXT,
    -- When to ask the service about it. NULL: when the user wants to know.
    check_at INTEGER,
    -- JSON: an earlier attempt that could still turn up at the service.
    doubt TEXT,
    UNIQUE (post_id, channel_id)
) STRICT;
CREATE INDEX open_delivery ON delivery (state) WHERE state IN ('pending', 'submitting', 'scheduled', 'unknown');
-- Threads whose replies can still fail.
CREATE INDEX unfinished_delivery ON delivery (state) WHERE state = 'published' AND check_at IS NOT NULL;

-- Files that a service has already, so that several channels and a retry can share them.
CREATE TABLE remote_media (
    media_id TEXT NOT NULL REFERENCES media (id) ON DELETE CASCADE,
    -- The organization at Buffer, or the address of Postiz.
    account TEXT NOT NULL,
    -- JSON: what the service calls the file.
    file TEXT NOT NULL,
    uploaded_at INTEGER NOT NULL,
    PRIMARY KEY (media_id, account)
) STRICT, WITHOUT ROWID;
