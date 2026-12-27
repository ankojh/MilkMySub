-- One run of one queued task. Its states and its pool lock are in the ledger
-- beside those of scheduled starts, with a kind of its own. "task" is no
-- reference, because the run stays when the user removes the task. "reset_at"
-- names the usage period: each one has at most one run.
CREATE TABLE job_attempts (
    attempt INTEGER PRIMARY KEY REFERENCES attempts ON DELETE CASCADE,
    task INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(json_valid(kind)),
    reset_at TEXT NOT NULL
) STRICT;

-- Set before the CLI gets a task, and then to the worst: "uncertain". A task
-- with an outcome never runs again, whatever stops the app in between.
ALTER TABLE queue_tasks ADD COLUMN outcome TEXT
    CHECK(outcome IN ('accepted','failed','uncertain'));

-- What a model wrote. Nothing wrote a result before this version.
DROP TABLE queue_results;
CREATE TABLE queue_results (
    task INTEGER PRIMARY KEY REFERENCES queue_tasks ON DELETE CASCADE,
    at TEXT NOT NULL,
    cut INTEGER NOT NULL CHECK(cut IN (0,1)),
    body TEXT NOT NULL CHECK(length(CAST(body AS BLOB)) <= 65536)
) STRICT;
ALTER TABLE queue_settings ADD COLUMN result_days INTEGER NOT NULL DEFAULT 7
    CHECK(result_days BETWEEN 1 AND 90);

-- Every approval so far was given while the app said that no task runs.
UPDATE queue_tasks SET approved=NULL;
