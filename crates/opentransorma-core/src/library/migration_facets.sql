-- Separators, Split Exceptions and derived Facets and Albums (crate::facets).

-- The Album a Song belongs to (derived): folded Album Artist + folded Album title, the
-- key of `album`. NULL when the Song has no Album: it is one of its Artists'
-- Singles & Loose Tracks.
ALTER TABLE song ADD COLUMN album_key TEXT;
CREATE INDEX song_album_key ON song (album_key);

-- Default Separators per Tag field. Keep in step with facets::DEFAULT_SEPARATORS.
-- Fields without any split on `\\` (Mp3tag's multi-value marker) only.
INSERT OR IGNORE INTO separator_default (field, ord, separator) VALUES
    ('ARTIST',      0, ', '),  ('ARTIST',      1, ', & '), ('ARTIST',      2, ' & '),
    ('ARTIST',      3, '\\'),
    ('ALBUMARTIST', 0, ', '),  ('ALBUMARTIST', 1, ', & '), ('ALBUMARTIST', 2, ' & '),
    ('ALBUMARTIST', 3, '\\'),
    ('GENRE',       0, ' / '), ('GENRE',       1, '; '),   ('GENRE',       2, '\\'),
    ('STYLE',       0, ' / '), ('STYLE',       1, '; '),   ('STYLE',       2, '\\');

-- Covers naming an Artist, Genre or Style by its most-used spelling.
DROP INDEX song_facet_value;
CREATE INDEX song_facet_value ON song_facet (facet, value_key, value);
