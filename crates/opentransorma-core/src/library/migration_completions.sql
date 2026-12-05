-- Completions in the tag editor (crate::tag_editor::completions): the values of the
-- fields it completes from the tag cache, by field, so listing one field's values reads
-- only that field's rows. Keep the list in step with completions::TAG_FIELDS (the
-- query repeats this condition word for word, so SQLite can use the index).
CREATE INDEX tag_completion ON tag (field, value, song_id)
WHERE field IN ('ARTIST', 'ALBUMARTIST', 'GENRE', 'STYLE', 'COMPOSER', 'LYRICIST',
                'CONDUCTOR', 'REMIXER', 'ARRANGER', 'PRODUCER', 'ORIGINALARTIST',
                'PUBLISHER', 'LABEL', 'GROUPING', 'MOOD');
