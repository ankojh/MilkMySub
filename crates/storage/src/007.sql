-- What a schedule needs besides its hours and message. A schedule without a
-- row here is incomplete and starts nothing. The row goes with its schedule.
-- Automatic sending is on only while "confirmed" is the current revision, so
-- an edit switches it off by itself.
CREATE TABLE plans (
    pool TEXT PRIMARY KEY REFERENCES schedules(pool) ON DELETE CASCADE,
    provider TEXT NOT NULL CHECK(json_valid(provider)),
    breaks TEXT NOT NULL CHECK(json_valid(breaks)),
    days_off TEXT NOT NULL CHECK(json_valid(days_off)),
    request_minute INTEGER CHECK(request_minute BETWEEN 0 AND 1439),
    active_minutes INTEGER CHECK(active_minutes BETWEEN 1 AND 65535),
    reserve INTEGER NOT NULL CHECK(reserve BETWEEN 0 AND 100),
    reminder INTEGER NOT NULL CHECK(reminder IN (0,1)),
    skipped TEXT,
    confirmed INTEGER
) STRICT;
