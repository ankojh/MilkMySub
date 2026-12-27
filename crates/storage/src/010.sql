-- The optional queue. It is off until the user switches it on. That is apart
-- from scheduled starts, which cannot switch it on.
CREATE TABLE queue_settings (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    enabled INTEGER NOT NULL DEFAULT 0 CHECK(enabled IN (0,1)),
    reset_minutes INTEGER NOT NULL DEFAULT 45 CHECK(reset_minutes BETWEEN 1 AND 1440),
    short_left INTEGER NOT NULL DEFAULT 40 CHECK(short_left BETWEEN 0 AND 99),
    idle_minutes INTEGER NOT NULL DEFAULT 20 CHECK(idle_minutes BETWEEN 1 AND 1440),
    long_left INTEGER NOT NULL DEFAULT 30 CHECK(long_left BETWEEN 0 AND 99)
) STRICT;
INSERT INTO queue_settings(singleton) VALUES(1);

-- "approved" is the digest of the data and the job that the user agreed to.
-- Every change of the job, its input or its account removes it. An ID is never
-- used again, so nothing that was agreed to can pass to another job.
CREATE TABLE queue_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    place INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(json_valid(kind)),
    provider TEXT NOT NULL CHECK(json_valid(provider)),
    pool TEXT NOT NULL REFERENCES pools,
    minutes INTEGER NOT NULL CHECK(minutes BETWEEN 1 AND 30),
    approved TEXT,
    paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1)),
    cancelled INTEGER NOT NULL DEFAULT 0 CHECK(cancelled IN (0,1))
) STRICT;

-- What the user selected. Apart from the usage logs, and never in a report.
CREATE TABLE queue_inputs (
    task INTEGER PRIMARY KEY REFERENCES queue_tasks ON DELETE CASCADE,
    file TEXT NOT NULL,
    body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) <= 65536)
) STRICT;

-- Nothing writes a result yet, because no task runs.
CREATE TABLE queue_results (
    task INTEGER PRIMARY KEY REFERENCES queue_tasks ON DELETE CASCADE,
    body TEXT NOT NULL
) STRICT;
