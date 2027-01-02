-- Groups of channels. `channels` has their ids, as JSON. `group` is a word of SQL.
CREATE TABLE channel_group (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    channels TEXT NOT NULL
) STRICT;
