# Search

Spec for v1. Vocabulary is from [`GLOSSARY.md`](../../GLOSSARY.md). The engine choice (SQLite FTS5, a "did you mean" fallback for typos, Tantivy as the upgrade path) is in [ADR 0001](../adr/0001-rust-core-tauri-react.md); background research is on the `research/fuzzy-search` branch. Built in `crates/opentransorma-core/src/search/`; the Search UI is in `app/src/search/`, over the `search_library` command (`app/src-tauri/src/search.rs`).

## What is searched

- **One document per Song**, with five columns: **title**, **Artists** (the Song's Artist and Album Artist Facet values, each name once), **Album** title, **Genres** and **Styles**. Multi-value fields are searched value by value, as split into Facets.
- **Ranking:** bm25 with column weights title 10, Artists 8, Album 4, Genres 2, Styles 2, so a title match beats an Artist match, which beats an Album match, which beats a Genre or Style match.
- **Not searched:** file paths and file names. The Files view filters paths itself. A Song with no title Tag is found only by its other fields.
- **Every Song is searched,** whatever its status (Missing, unimportable…). How to show those is up to the UI. A Song with nothing to search by (Tags not read yet) isn't in the index.

## Folding

Text is indexed and queried through one function, `search::search_text`: the shared fold in `fold.rs` (NFKD, combining marks dropped, lower case, and `ø`→`o`, `æ`→`ae`, `ß`→`ss`, `ł`→`l`, `đ`/`ð`→`d`, `œ`→`oe`, `þ`→`th`), then apostrophes removed (`'`, `’`, `‘`, `ʼ`, `` ` ``, `´`). So `2lot` finds `2LØT`, `journee` finds `Journée` and `dont` finds "Don’t". Without removing apostrophes, the tokenizer would split "Don’t" into `don` and `t`.

The FTS5 tokenizer is `unicode61 remove_diacritics 2`. It splits on anything that isn't a letter, number or private-use character, so `AC/DC` is the two words `ac` and `dc`.

## Queries

- **Every word is a prefix, and all must match.** `kar mon` finds "Karimo Monday" and "Monday Karimo", and `be` finds "Beyoncé" while it's being typed. A query is split into words the way the tokenizer splits text, and each word is quoted, so FTS5 syntax (`AND`, `NOT`, `-`, `"`, `*`, `column:`) is just text.
- **A query with no letters or numbers** finds nothing.
- **Results:** up to the number asked for, best first, with a flag saying whether more Songs match. Equal scores keep index order.
- **Very broad queries:** ranking costs about a microsecond per matching Song. When more than **10,000** Songs match, only the first 10,000 in index order are ranked. This only affects one- or two-letter queries in a large Library, and the next letter typed narrows the matches.

## Did you mean

When a search finds nothing, the app looks for a respelt query in the index's own vocabulary (`fts5vocab`):

- **Which words get respelt:** any word that no indexed word starts with. Words with fewer than 3 letters are never respelt. Respelling stops if a word has no close match.
- **How close:** edit distance (insertion, deletion, substitution, or swapping two neighbouring letters) between the word and the **start** of an indexed word. A word still being typed (`jorn`) matches `journee`, and so does a finished one (`jornee`). Words of up to 5 letters may be 1 edit away; longer ones may be 2.
- **Choosing:** fewest edits, then the word in the most Songs, then the shortest word.
- **Which indexed words are compared:** only those starting with the typed word's first or second letter. This keeps the lookup to a small slice of the vocabulary. A swapped or extra first letter is corrected; a wrong or missing first letter isn't.
- **Offered only if it finds something.**
- **Spelt the Library's way.** The index holds folded text, so each respelt word is shown the way the Library spells it: the most common spelling of that word among the titles, Albums, Artists, Genres and Styles of up to 50 Songs containing it (ties: the smallest, so "Journée" beats "journée"). Words that needed no respelling stay as typed. So `jornee` suggests "Journée" and `beyocne HALO` suggests "Beyoncé HALO". A word the Library only has inside a longer one (rare) is shown folded.

## Artists and Albums

The grouped results also list Artists and Albums whose names match (`search::artists`, `search::albums`), so a Song's title never makes its Artist or Album match.

- **Matching:** every query word must start a word of the Artist's name, or of the Album's title or Album Artist, compared as `search_text`.
- **Ranking, Artists:** names starting with the whole query first, then shorter names, then by name.
- **Ranking, Albums:** titles starting with the whole query first, then titles matching every word on their own, then Albums found through their Album Artist; within each, shorter titles, then by title.
- **Where they come from:** Artists from the derived `artist` table, read in full on every keystroke (it has one row per Artist, a fraction of the Songs). There can be as many Albums as Songs, too many to read per keystroke, so Albums are the Albums of Songs whose Album or Artists columns match in `song_search`, then checked as above. Like Song ranking, at most the first **2,000** such Songs (in index order) are looked at, which only affects one- or two-letter queries in a large Library. A compilation's Album Artist ("Various Artists") is in no Song's Artists, so compilations are found by title only.

## Search UI

Following the [Navigation decision](https://github.com/dorianclay/OpenTransorma/issues/7): a search box at the top that drops down grouped results as you type, and a full results page on Enter.

- **Focus:** `/` (outside a text field) or Cmd/Ctrl+F focuses the box.
- **Drop-down:** up to 4 Artists, 4 Albums and 6 Songs, in that order, then "Show all results". Up/Down move through them (focus stays in the box), Enter opens the one picked, or the results page if none is, and Escape closes the list (a second Escape leaves the box).
- **Choosing:** an Artist or Album opens its page. A Song **opens** rather than plays (#127): a Song on an Album opens that Album's page with the Song highlighted (selected and focused) and scrolled into view; a Song on no Album opens its Song page. This is the same `openSong` the player bar uses ([Browse](browse.md#opening-a-song)).
- **Playing from the drop-down:** Shift+Enter on a picked Song, or the small Play button on the Song under the pointer or picked with the keyboard (not a tab stop: focus stays in the box). The Queue is replaced by the drop-down's Songs, from that one, started from the search.
- **Results page:** up to 30 Artists, 30 Albums and 500 Songs, saying when more match ("add words to narrow the search"). Its Songs are a Song table like every other one: a click selects a row and a double-click or Enter plays, and its menu's **Show song details** opens it. Playing a Song replaces the Queue with the Songs listed, from that one, started from the search. Song rows have the usual [Song menu](browse.md#right-click-menus); Artists and Albums, here and in the drop-down, have [theirs](browse.md#right-click-menus). The page searches again (at most once a second) as Songs change, e.g. during a scan.
- **Every status is shown:** Missing, unresolved and unimportable Songs are listed and marked "(missing)" etc. and greyed, as the Files view does; Cloud-only Songs are marked "(cloud-only)". The Queue skips Songs it can't play.
- **Nothing found:** "Nothing matches …" and, when there is one, "Did you mean …?", which searches for the suggestion (in the drop-down it replaces the query; on the results page it opens the suggestion's results).
- **Keeping up with typing:** the box searches once typing pauses for 60 ms, under the gap between most keystrokes, so results follow each key while a burst of keys costs one search. While an answer is on its way the previous results stay up, so nothing flickers. Only the answer to the newest query is shown, whatever order answers arrive in. Searches run on the Library thread like every Library command; a drop-down search still waiting there when a newer one arrives is skipped rather than run.

## Keeping the index up to date

The index is derived (see [Library Database](library-database.md#what-is-stored-vs-derived)) and lives in the Library Database, so it travels in the Snapshot.

- **`song_search`:** a contentless FTS5 table (`contentless_delete=1`, `prefix='1 2 3'`) holding only the folded text, not a copy of it. bm25 weights are stored as the table's `rank`.
- **`search_doc`:** maps each document to its Song. Songs are keyed by a BLOB, so `song`'s implicit rowid may be renumbered by `VACUUM` and by publishing a Snapshot. `search_doc`'s `INTEGER PRIMARY KEY` is kept.
- **`song_search_vocab`:** the vocabulary used by "did you mean".
- **Updates:** whenever Facets are derived for some Songs (the tag readers after every batch, a Song's own Separators, and tag writes), those Songs' documents are replaced in the same transaction. When every Song is re-derived (Separators, Split Exceptions or Facet fields changed), the index is rebuilt. A deleted Song leaves the index through a trigger.
- **Migration:** a Library migrated from before the index has it built during the migration.
- **Repair:** `search::rebuild_index` rebuilds it from `song` and `song_facet`.

## Speed

Measured by the ignored test `search::tests::searches_100k_songs_within_a_keystroke` (release build, synthetic Library of 100,000 Songs with a 64,000-word vocabulary). It types queries a letter at a time, including misspelt ones, and runs what the Search UI runs on each keystroke (Songs, Artists and Albums), and asserts every keystroke takes under 50 ms. Run it with `cargo test -p opentransorma-core --release -- --ignored --nocapture searches_100k`.

Measured on an Apple-silicon Mac while it was heavily loaded by other work (load average 20–40), so these numbers are pessimistic. Each keystroke here is a Song search plus Artists and Albums, as the Search UI runs it:

- **Slowest keystroke:** about 18 ms after a first scan or a rebuild (`ka r`; Songs about 8 ms, Albums about 13 ms, Artists about 2 ms). About 40 ms after every Song was re-indexed once (the deleted documents left behind slow FTS5 lookups until it merges them away). Songs alone measured about 8 ms, 25 ms and 7 ms before the Search UI.
- **Building:** the index adds roughly 60–110 µs per Song to tag recording. A full rebuild takes about 1.7 s.

## Not in v1

- **Typo-tolerant results inline.** v1 only suggests a respelling. Tantivy is the upgrade path (ADR 0001).
- **Infix matching** (`arimo` finding "Karimo"), and CJK words found from the middle of a run of characters. This would need a trigram index. `坂本` finds `坂本龍一`, but `龍一` doesn't.
- **Field filters** (`artist:…`), and searching Composer, Grouping or other Tags.
