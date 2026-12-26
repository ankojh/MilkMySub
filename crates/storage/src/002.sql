CREATE TABLE installations (
    id TEXT PRIMARY KEY,
    provider TEXT NOT NULL,
    cli_version TEXT NOT NULL
) STRICT;

CREATE TABLE accounts (
    account TEXT NOT NULL,
    workspace TEXT NOT NULL,
    label TEXT NOT NULL,
    plan TEXT NOT NULL,
    PRIMARY KEY(account,workspace)
) STRICT;

CREATE TABLE pools (
    id TEXT PRIMARY KEY,
    account TEXT NOT NULL,
    workspace TEXT NOT NULL,
    allowance TEXT NOT NULL,
    UNIQUE(account,workspace,allowance),
    FOREIGN KEY(account,workspace) REFERENCES accounts
) STRICT;

CREATE TABLE observations (
    id INTEGER PRIMARY KEY,
    pool TEXT NOT NULL REFERENCES pools,
    installation TEXT NOT NULL REFERENCES installations,
    observed_at TEXT NOT NULL,
    meter TEXT NOT NULL
) STRICT;
CREATE INDEX recent ON observations(pool,observed_at DESC);
CREATE INDEX expiry ON observations(observed_at);

CREATE TABLE schedules (
    pool TEXT PRIMARY KEY REFERENCES pools,
    revision INTEGER NOT NULL CHECK(revision>=0),
    zone TEXT NOT NULL CHECK(length(zone)>0),
    weekdays INTEGER NOT NULL CHECK(weekdays BETWEEN 0 AND 127),
    start_minute INTEGER NOT NULL CHECK(start_minute BETWEEN 0 AND 1439),
    end_minute INTEGER NOT NULL CHECK(end_minute BETWEEN 0 AND 1439)
) STRICT;
CREATE TABLE messages (
    pool TEXT PRIMARY KEY REFERENCES pools,
    body TEXT NOT NULL
) STRICT;

CREATE TABLE attempts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    pool TEXT NOT NULL REFERENCES pools,
    kind TEXT NOT NULL,
    slot TEXT NOT NULL,
    until_at TEXT NOT NULL CHECK(until_at>slot),
    work_date TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision>=0),
    UNIQUE(pool,kind,slot)
) STRICT;
CREATE TABLE transitions (
    id INTEGER PRIMARY KEY,
    attempt INTEGER NOT NULL REFERENCES attempts ON DELETE CASCADE,
    state TEXT NOT NULL CHECK(state IN ('claimed','dispatching','accepted','skipped','failed','uncertain')),
    at TEXT NOT NULL,
    reason TEXT NOT NULL,
    UNIQUE(attempt,state)
) STRICT;
CREATE INDEX latest ON transitions(attempt,id DESC);
