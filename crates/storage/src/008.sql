-- Whose CLI and which zone a request was planned for. Only Activity reads
-- them. They stay when the schedule changes or goes.
ALTER TABLE attempts ADD COLUMN provider TEXT;
ALTER TABLE attempts ADD COLUMN zone TEXT;

-- The last reason why a workday's request did not start. Only Activity and
-- reminders read this. Nothing that decides about a request ever does.
CREATE TABLE blocks (
    pool TEXT NOT NULL REFERENCES pools,
    work_date TEXT NOT NULL,
    provider TEXT NOT NULL,
    zone TEXT NOT NULL,
    planned TEXT NOT NULL,
    at TEXT NOT NULL,
    reason TEXT NOT NULL,
    PRIMARY KEY(pool,work_date)
) STRICT;
CREATE INDEX blocks_expiry ON blocks(at);

-- A row is here before its reminder is shown, so nothing shows it twice. It
-- has no text. Clearing and expiring history keep it.
CREATE TABLE reminders (
    pool TEXT NOT NULL REFERENCES pools,
    event TEXT NOT NULL CHECK(event IN ('start','reset','sign_in','blocked')),
    work_date TEXT NOT NULL,
    at TEXT NOT NULL,
    PRIMARY KEY(pool,event,work_date)
) STRICT;

-- Quiet hours are local clock minutes. Both are null when there are none.
ALTER TABLE preferences ADD COLUMN quiet_start INTEGER CHECK(quiet_start BETWEEN 0 AND 1439);
ALTER TABLE preferences ADD COLUMN quiet_end INTEGER CHECK(quiet_end BETWEEN 0 AND 1439);
ALTER TABLE preferences ADD COLUMN reminder_details INTEGER NOT NULL DEFAULT 0
    CHECK(reminder_details IN (0,1));
