ALTER TABLE preferences ADD COLUMN close_to_tray INTEGER NOT NULL DEFAULT 0
    CHECK(close_to_tray IN (0,1));
