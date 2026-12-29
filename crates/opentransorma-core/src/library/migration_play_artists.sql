-- A Play's Artists one by one, as the Library split them at play time (a JSON array of
-- names, in order), beside the joined text in `artist`: Last.fm takes the first one, and
-- the joined text can't be split reliably later. NULL for Plays recorded before this and
-- for Songs without an Artist.
ALTER TABLE play ADD COLUMN artists TEXT;
