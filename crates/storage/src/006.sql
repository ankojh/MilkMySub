-- The reset that a provider reported for the usage period an accepted request
-- started. Acceptance itself is a transition and never depends on this.
CREATE TABLE confirmations (
    attempt INTEGER PRIMARY KEY REFERENCES attempts ON DELETE CASCADE,
    reset_at TEXT NOT NULL
) STRICT;
