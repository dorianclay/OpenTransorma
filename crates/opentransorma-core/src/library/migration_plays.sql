-- Folding Play events: how far each event file has been read into this database.
-- `file` is the path under `.opentransorma/events/` ("<device-id>/<yyyy-mm>.jsonl");
-- `folded_bytes` always ends just after a complete line. The offsets travel with the
-- Snapshot, so they always describe the `play` rows this copy holds.
CREATE TABLE play_event_file (
    file         TEXT    NOT NULL PRIMARY KEY,
    folded_bytes INTEGER NOT NULL
) WITHOUT ROWID;

-- Play counts and last played are derived from Listening History, never stored.
CREATE VIEW song_play_stats AS
SELECT song_id, count(*) AS play_count, max(started_at) AS last_played_at
FROM play
WHERE song_id IS NOT NULL
GROUP BY song_id;
