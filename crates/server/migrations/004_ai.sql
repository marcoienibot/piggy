-- none: nobody wrote one. pending: the AI is about to. ai, user: who wrote the text.
ALTER TABLE media ADD COLUMN alt_source TEXT NOT NULL DEFAULT 'none';
-- When the AI may write it, or 0 if the user asked for it.
ALTER TABLE media ADD COLUMN alt_due INTEGER NOT NULL DEFAULT 0;
-- Why the AI wrote none, for the user.
ALTER TABLE media ADD COLUMN alt_problem TEXT;
UPDATE media SET alt_source = 'user' WHERE alt_text != '';

-- What the user changed about an AI button, as JSON. The web app has the default buttons.
CREATE TABLE ai_action (
    id TEXT PRIMARY KEY,
    changes TEXT NOT NULL
) STRICT;

-- The check allows a single row. It is missing until the user changes something.
CREATE TABLE ai_settings (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    changes TEXT NOT NULL
) STRICT;
