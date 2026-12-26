CREATE TABLE preferences (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    scheduling INTEGER NOT NULL DEFAULT 0 CHECK(scheduling IN (0,1)),
    retention_days INTEGER NOT NULL DEFAULT 30 CHECK(retention_days BETWEEN 0 AND 65535)
) STRICT;
INSERT INTO preferences(singleton) VALUES(1);
