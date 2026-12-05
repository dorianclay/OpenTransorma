-- The Housekeeping Crate (crate::housekeeping, docs/spec/housekeeping-crate.md).
--
-- A Song is New when it was first seen after the Library's first scan, so that time is
-- kept in `library_setting` (`crate.first_scan_at`, Unix ms), written by the first scan.
-- A Library scanned before this was recorded gets the time its earliest Song was first
-- seen: every Song of a first scan has the same `first_seen_at`.
INSERT OR IGNORE INTO library_setting (key, value)
SELECT 'crate.first_scan_at', CAST(first_scan AS TEXT)
FROM (SELECT min(first_seen_at) AS first_scan FROM song)
WHERE first_scan IS NOT NULL;

-- Missing, unresolved and unimportable Songs are looked up by status.
CREATE INDEX song_status ON song (status);
