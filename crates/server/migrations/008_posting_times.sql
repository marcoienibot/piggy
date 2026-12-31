-- When the user usually posts. The check allows a single row. times is JSON, see posting_times.rs.
CREATE TABLE posting_times (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    times TEXT NOT NULL
) STRICT;
