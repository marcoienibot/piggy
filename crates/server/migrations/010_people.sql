-- The address book. `texts` has what to write instead of the name, by network, as JSON.
CREATE TABLE person (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    texts TEXT NOT NULL
) STRICT;

-- The texts of `content` as the user wrote them, as JSON, if there are names from the address book in them.
ALTER TABLE delivery ADD COLUMN texts_with_names TEXT;
