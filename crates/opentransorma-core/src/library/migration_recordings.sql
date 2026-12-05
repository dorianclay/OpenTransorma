-- Recordings (docs/spec/library-database.md: recording, recording_link).
--
-- `isrc_key` is derived: the Song's ISRC normalised (upper case, no hyphens or spaces),
-- or NULL when it isn't a well-formed ISRC. Songs are grouped into Recordings by it.
ALTER TABLE song ADD COLUMN isrc_key TEXT;
CREATE INDEX song_isrc_key ON song (isrc_key);
CREATE INDEX song_recording ON song (recording_id);
CREATE INDEX recording_link_other ON recording_link (other_song_id);
