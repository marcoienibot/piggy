-- A browser that gets notifications. It goes away together with its session.
CREATE TABLE subscription (
    token_hash BLOB PRIMARY KEY REFERENCES session (token_hash) ON DELETE CASCADE,
    -- The address at the push service of the browser.
    endpoint TEXT NOT NULL UNIQUE,
    -- The public key of the browser, and a secret that only it and Piggy know. What is encrypted with them, only the
    -- browser can read.
    p256dh BLOB NOT NULL,
    auth BLOB NOT NULL
) STRICT, WITHOUT ROWID;

-- Shows the push services that a message comes from the Piggy that the browser asked for it. The check allows a single
-- row. It is missing until the first browser wants notifications.
CREATE TABLE push_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    pkcs8 BLOB NOT NULL
) STRICT;

-- The deliveries that need the user, and that they have heard of. See notify.rs.
CREATE TABLE known_problem (
    delivery_id TEXT NOT NULL,
    -- The one of the delivery at that time.
    request TEXT NOT NULL,
    -- What was wrong.
    kind TEXT NOT NULL,
    PRIMARY KEY (delivery_id, request, kind)
) STRICT, WITHOUT ROWID;

-- Those that can need the user.
CREATE INDEX troubled_delivery ON delivery (state)
    WHERE state IN ('failed', 'unknown', 'pending') OR (state = 'published' AND error IS NOT NULL);
