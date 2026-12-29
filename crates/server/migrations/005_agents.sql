-- With a token, an agent can use the MCP server and nothing else.
CREATE TABLE token (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    token_hash BLOB NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    -- Can be some minutes behind.
    last_used_at INTEGER
) STRICT;

-- The name of the first token with which an agent wrote in the post. NULL if only the user did.
ALTER TABLE post ADD COLUMN origin TEXT;

-- What agents saw of drafts, to merge their changes with what the user wrote since. Only the latest are kept.
CREATE TABLE seen_draft (
    -- The hash of the data.
    version TEXT PRIMARY KEY,
    -- JSON, see mcp/draft.rs.
    data TEXT NOT NULL,
    seen_at INTEGER NOT NULL
) STRICT, WITHOUT ROWID;
