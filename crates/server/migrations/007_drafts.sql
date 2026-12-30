-- The draft at a network that becomes the post. JSON, see `Draft` in delivery.rs.
ALTER TABLE delivery ADD COLUMN draft TEXT;
