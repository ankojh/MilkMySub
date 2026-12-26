-- What the user decided in setup. No row, or a null, means not yet.
CREATE TABLE connections (
    provider TEXT PRIMARY KEY,
    connected INTEGER CHECK(connected IN (0,1)),
    -- The CLI the user chose, and the resolved file they confirmed.
    path TEXT,
    confirmed TEXT CHECK(confirmed IS NULL OR path IS NOT NULL)
) STRICT;
ALTER TABLE preferences ADD COLUMN setup_finished INTEGER NOT NULL DEFAULT 0
    CHECK(setup_finished IN (0,1));
