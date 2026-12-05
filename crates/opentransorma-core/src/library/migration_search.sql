-- The search index (crate::search, docs/spec/search.md). Derived: rebuildable at any
-- time from `song` and `song_facet`; nothing in it is truth.

-- Which Song each search document is. `song.id` is a BLOB, so `song` has an implicit
-- rowid that VACUUM (and so publishing a Snapshot) may renumber; this table's
-- INTEGER PRIMARY KEY is kept, so the index stays valid in every copy.
CREATE TABLE search_doc (
    doc     INTEGER PRIMARY KEY,
    song_id BLOB    NOT NULL UNIQUE
);

-- Folded text only (crate::search::search_text), so `2lot` finds `2LØT`. Contentless:
-- the text is already in `song` and `song_facet`, so the index doesn't keep a copy.
CREATE VIRTUAL TABLE song_search USING fts5 (
    title, artists, album, genres, styles,
    content = '',
    contentless_delete = 1,
    tokenize = 'unicode61 remove_diacritics 2',
    prefix = '1 2 3'
);
-- Ranking: bm25 with column weights, title > artists > album > genres = styles.
INSERT INTO song_search (song_search, rank) VALUES ('rank', 'bm25(10.0, 8.0, 4.0, 2.0, 2.0)');

-- The index's terms, for "did you mean".
CREATE VIRTUAL TABLE song_search_vocab USING fts5vocab (song_search, 'row');

-- A Song removed from the Library leaves the index with it.
CREATE TRIGGER song_search_forget AFTER DELETE ON song BEGIN
    DELETE FROM song_search WHERE rowid IN (SELECT doc FROM search_doc WHERE song_id = old.id);
    DELETE FROM search_doc WHERE song_id = old.id;
END;
