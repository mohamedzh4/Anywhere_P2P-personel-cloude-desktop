-- Usage counters of the shared relay (one row per PC/month, PC/day,
-- address/day, day and month). `exp`: when the row may be deleted.
CREATE TABLE IF NOT EXISTS uses (k TEXT PRIMARY KEY, n INTEGER NOT NULL, exp INTEGER NOT NULL);
