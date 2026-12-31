-- When the user or an agent last changed something in the post. NULL if that was before Piggy kept it.
ALTER TABLE post ADD COLUMN edited_at INTEGER;
