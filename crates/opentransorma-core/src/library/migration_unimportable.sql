-- Why each Unimportable Song can't be imported (#120), for the Housekeeping Crate:
-- `unimportable_cause` is what it explains in plain words (crate::tags::UnimportableCause:
-- 'not_audio', 'empty', 'damaged', 'unsupported', 'protected') and
-- `unimportable_detail` the reader's technical message. NULL for every other Song.
ALTER TABLE song ADD COLUMN unimportable_cause TEXT;
ALTER TABLE song ADD COLUMN unimportable_detail TEXT;

-- Songs found Unimportable before this are read again by the next tag reading: MP3s
-- lofty refused but the player plays are imported now, and the rest get their reason.
UPDATE song SET tags_state = 'stale' WHERE status = 'unimportable';
