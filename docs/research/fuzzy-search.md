# Fuzzy search at 100k Songs

Research for [issue #6](https://github.com/dorianclay/OpenTransorma/issues/6).

**Question.** What are the options for instant (<50 ms per keystroke) fuzzy search across Song title, artist, album, genre, style and file path at 100k Songs? The candidates are SQLite FTS5 (including the trigram tokenizer and spellfix1), in-memory fuzzy matchers (nucleo, fzf-style, Fuse.js, MiniSearch, uFuzzy), and Tantivy or Lucene-style indexes. Each is judged on typo tolerance, prefix and subsequence matching, ranking, Unicode folding, memory, build and update time, and fit with each candidate stack.

## TL;DR

- **Every serious option meets the 50 ms budget at 100k Songs except Fuse.js.** In my measurement Fuse.js took 0.4 to 1.3 s per query. Single-threaded nucleo is borderline once file paths are included. Choose on match semantics and integration cost, not raw speed.
- **Default for every stack: SQLite FTS5 inside the Library Database.** Use an external-content table over *pre-folded* search columns, the `unicode61 remove_diacritics 2` tokenizer, a `prefix='1 2 3'` index, every typed term rewritten as `"term"*` and ANDed together, and ranking by `bm25()` with column weights (title > artist > album > genre/style > path). Queries take 0.03 to 13 ms. A second **trigram** table adds infix and CJK substring matching (0.3 to 2.7 ms).
- **FTS5 has no typo tolerance.** Add it as a fallback only when a query returns few or no results: a "did you mean" step that runs edit distance over the FTS5 vocabulary (`fts5vocab`), or the `spellfix1` extension. spellfix1 is a separately compiled loadable extension that no bundled build ships.
- **Fold Unicode yourself before indexing.** `remove_diacritics` and NFKD both fail to turn `Ø` into `o`, so `2lot` does **not** find `2LØT` with stock FTS5 (verified below). An app-side fold function (NFKD, strip marks, plus a small table: ø→o, æ→ae, ß→ss, ł→l, đ→d, œ→oe, þ→th) applied to both data and query fixes this in every engine.
- **Per stack:** Rust/Tauri should use FTS5, with Tantivy as the upgrade path if typo-tolerant ranking becomes a requirement. Electron/TS should use FTS5 via better-sqlite3; MiniSearch is the in-renderer alternative. Flutter, Qt/C++ and .NET/Avalonia should use FTS5 (it ships in their default SQLite builds). See [Recommendation per stack](#recommendation-per-stack).

## What each technique gives you

### SQLite FTS5 (unicode61 tokenizer)

- **Prefix matching:** `"term"*` marks a prefix token. A `prefix='2 3'` option builds extra indexes so short prefixes stay fast ([FTS5 §3.3, §4.2](https://www.sqlite.org/fts5.html)). This gives "search as you type" over whole words.
- **Ranking:** `bm25(tbl, w1, w2, …)` takes per-column weights, and "better matches are assigned numerically lower values"; k1=1.2 and b=0.75 are hard-coded ([§5.1.1](https://www.sqlite.org/fts5.html)). `highlight()` gives match markup for the UI ([§5.1.2](https://www.sqlite.org/fts5.html)).
- **Diacritics:** `remove_diacritics 2` "correctly removes diacritics from all Latin characters". The default `1` misses codepoints that carry more than one diacritic ([§4.3.1](https://www.sqlite.org/fts5.html)). Option `2` was added in [3.27.0 (2019-02-07)](https://www.sqlite.org/changes.html). Characters with no decomposition, such as **Ø, Æ, ß, Ł**, are *not* letters with diacritics and are not folded. See the measurement below.
- **CJK:** unicode61 tokens are runs of category `L* N* Co` characters ([§4.3.1](https://www.sqlite.org/fts5.html)), so an unspaced CJK run becomes one token. I verified that `坂本龍一` is found by `"坂本"*` and by `"坂本龍一"`, but **not** by `"龍一"`, because only prefixes of the run match.
- **Typo tolerance:** none.
- **Keeping it in sync:** external-content tables (`content='song'`) store no second copy of the text. The app or triggers must keep the index consistent, and `'rebuild'` repairs it ([§4.4](https://www.sqlite.org/fts5.html)). Contentless-delete tables arrived in [3.43.0](https://www.sqlite.org/changes.html).
- **Size knob:** `detail=column`/`none` shrink the index substantially (the docs' example: 743 MiB full vs 340 MiB column vs 134 MiB none). The trade-off is that phrase and NEAR queries go away ([§4.6](https://www.sqlite.org/fts5.html)).

### SQLite FTS5 trigram tokenizer

- **Infix matching:** "treats each contiguous sequence of three characters as a token, allowing FTS5 to support more general substring matching". It also accelerates `LIKE`/`GLOB` ([§4.3.4](https://www.sqlite.org/fts5.html)). Added in [3.34.0 (2020-12-01)](https://www.sqlite.org/changes.html).
- **Limits:** "Substrings consisting of fewer than 3 unicode characters do not match any rows". A 1 to 2 character query needs a different path, such as a prefix query on the unicode61 table or a `LIKE` scan. With `remove_diacritics 1`, LIKE/GLOB are no longer index-accelerated ([§4.3.4](https://www.sqlite.org/fts5.html)). The trigram `remove_diacritics` option is documented on the current FTS5 page, but the changelog does not list when it was added, so verify it against whichever SQLite version ships.
- **CJK:** works for any 3+ character substring (verified: `"坂本龍"` finds `坂本龍一`). It is the natural complement to unicode61 for CJK.
- **Typo tolerance:** none. Its main use is matching the middle of words (`arimo` → `Karimo…`).

### spellfix1

- A virtual table that "can be used to suggest corrections to misspelled words" against a vocabulary. It ranks by edit distance adjusted by word frequency and uses a phonetic-key prefix (`scope`) to avoid a brute-force scan ([spellfix1](https://www.sqlite.org/spellfix1.html)).
- "Not included in the SQLite amalgamation and is not a part of any standard SQLite build. It is a loadable extension" ([spellfix1](https://www.sqlite.org/spellfix1.html)). Using it means compiling `ext/misc/spellfix.c` for 3 OSes and loading it at runtime. It fits a "did you mean …?" fallback, not the primary path. A cheaper equivalent is to read terms from `fts5vocab` into memory once (artist and album vocabulary is small) and run Levenshtein in app code when FTS returns 0 rows.

### Tantivy (Rust; Lucene-style)

- **Matching and ranking:** `QueryParser::set_field_boost`, `set_field_fuzzy(field, prefix, distance, transpose_cost_one)` (fuzzy *and* prefix per field), and `set_conjunction_by_default` ([QueryParser docs](https://docs.rs/tantivy/latest/tantivy/query/struct.QueryParser.html)). `FuzzyTermQuery` matches terms "within Levenshtein distance" via an automaton ([FuzzyTermQuery](https://docs.rs/tantivy/latest/tantivy/query/struct.FuzzyTermQuery.html)). Tantivy 0.27's `FuzzyTermQuery::automaton` rejects distances ≥3 ("Choose a value less than 3", `src/query/fuzzy_query.rs`), and Lucene's equivalent caps at 2 edits ([Lucene FuzzyQuery](https://lucene.apache.org/core/9_0_0/core/org/apache/lucene/search/FuzzyQuery.html)).
- **Folding:** `LowerCaser`, `AsciiFoldingFilter` and `NgramTokenizer` are built in ([tokenizer module](https://docs.rs/tantivy/latest/tantivy/tokenizer/index.html)). AsciiFoldingFilter *does* fold `Ø→O` (verified: `2lot` matched). CJK segmentation needs an external tokenizer crate, such as lindera or jieba.
- **Cost:** a second on-disk index outside the Library Database, so it is not inside the SQLite transaction. Updates become visible on `commit` plus reader reload ([crate docs](https://docs.rs/tantivy/latest/tantivy/)). This adds a consistency and rebuild path to own.

### nucleo (Rust; fzf-style subsequence)

- **Ranking and speed:** uses "the exact same scoring system as fzf" with a better Smith-Waterman. The authors claim "significantly faster" than fzf and "often around six times faster" than skim ([nucleo README](https://github.com/helix-editor/nucleo)).
- **Unicode:** grapheme-aware. `Config::normalize` normalizes "latin script characters to ASCII" ([Config](https://docs.rs/nucleo-matcher/latest/nucleo_matcher/struct.Config.html)).
- **Scaling:** the high-level `nucleo` crate runs a worker threadpool ("one thread per hardware thread") with a non-blocking `tick(10ms)` ([Nucleo](https://docs.rs/nucleo/latest/nucleo/struct.Nucleo.html)). `reparse(..., append: true)` restricts work when the new query extends the old one, which is the usual case while typing ([MultiPattern::reparse](https://docs.rs/nucleo/latest/nucleo/pattern/struct.MultiPattern.html)). The low-level matcher warns that "using `nucleo-matcher` directly in your ui loop will be very slow" for large sets ([nucleo-matcher](https://docs.rs/nucleo-matcher/latest/nucleo_matcher/)).
- **Semantics:** subsequence matching over long concatenated strings is very permissive. In my run `kar` matched 35–68k of 100k Songs. Ranking makes the top rows good, but "number of results" means little. This suits a file-path or "jump to" palette better than the main library filter.

### JS in-memory libraries

- **uFuzzy:** no index; init under 1 ms. `intraMode: 1` allows one error per term (substitution, transposition, insertion, deletion). `uFuzzy.latinize()` folds accents. It is Latin-optimized, and `{unicode: true}` is "50%-75% slower" ([uFuzzy README](https://github.com/leeoniya/uFuzzy)). The author's own benchmark on 162k phrases reports 7.4 MB retained, versus 13.9 MB for Fuse.js and 67 MB for MiniSearch, and 434 ms for 86 searches versus 33.9 s for Fuse.js. The author notes the benchmark is biased toward their use case.
- **MiniSearch:** inverted index with `prefix: true`, `fuzzy: 0.2` (edit distance relative to term length), per-field `boost`, `autoSuggest`, and add, remove or discard at any time. By default "terms are downcased, and otherwise no other normalization is performed", so diacritic folding goes in `processTerm` ([MiniSearch docs](https://lucaong.github.io/minisearch/), [source](https://github.com/lucaong/minisearch/blob/master/src/MiniSearch.ts)).
- **Fuse.js:** Myers by default since 7.6 (Bitap before). Options include `ignoreDiacritics`, per-key weights, and `ignoreLocation`. Bitap "rescans the text once for each typo it allows" ([Fuse.js fuzzy search](https://www.fusejs.io/fuzzy-search.html)). It does a linear scan with an expensive per-item scorer, which is too slow at 100k (below).

## Measurements

These are my own throwaway benchmarks, for orders of magnitude only. Setup: 100,000 synthetic Songs (random syllable titles, artists and albums; about 5% of words drawn from `Journée, 2LØT, Beyoncé, Sigur Rós, Mötley Crüe, 坂本龍一, 東京, Ólafur Arnalds, Café Tacvba, Røyksopp`; 8 genres; full file path), on an Apple M1 Pro. Each time is the best of 5 runs and returns the top 50 rows where the engine supports a limit. Real music metadata has longer, more varied vocabulary, so expect somewhat more work per query.

**SQLite 3.45.3 FTS5** (via Python `sqlite3`; the song table itself was 11.7 MB):

| Index | Build (rebuild) | Extra DB size | Query examples |
|---|---|---|---|
| unicode61 `remove_diacritics 2`, `prefix='1 2 3'` | 1.06 s | +34 MB | `"journee"*` 1.7 ms; `"ka"*` 13 ms; `"k"*` 13 ms; `"kari"* "mo"*` 1.3 ms; `"2løt"*` 1.6 ms; **`"2lot"*` 0 rows** |
| trigram `remove_diacritics 1` | 1.27 s | +40 MB | `"journee"` 2.7 ms; `"arimo"` (infix) 0.7 ms; `"坂本龍"` 1.4 ms; `"kar" "mon"` 0.3 ms; **`"ka"` 0 rows** (<3 chars); **`"2lot"` 0 rows** |

Incremental updates: 1,000 Song edits (delete plus re-insert in *both* FTS tables, one transaction) took 1.6 s, about 1.6 ms per Song. A full rebuild of either index takes about 1 s.

**Rust (release build), Tantivy 0.27 and nucleo-matcher 0.3.1:**

| Engine | Build | Memory/disk | Query examples |
|---|---|---|---|
| Tantivy, `SimpleTokenizer+LowerCaser+AsciiFoldingFilter`, title×3 / artist×2.5 boost, prefix+fuzzy(1) on all fields, AND | 0.8 s | 8 MB on disk (no stored fields) | `journee` 0.6 ms; **`jornee` (typo) 0.6 ms, found**; `kar` 4.7 ms; `kar mon` 7.1 ms; **`2lot` 0.3 ms, found** |
| nucleo-matcher, single thread, one line per Song (title–style, no path) | 44 ms | about 4 bytes/char (UTF-32) | `journee` 17 ms; `kar` 25 ms; `kar mon` 37 ms; `2lot` 16 ms, found; `坂本` 17 ms |
| same, *including file path* | 76 ms | about 2× | 34–110 ms. Over budget single-threaded; use the `nucleo` threadpool and `append` |

**Node 23, JS libraries** (heap deltas measured after a forced GC):

| Library | Build | Heap | Query examples |
|---|---|---|---|
| uFuzzy 1.0.19 (`intraMode:1`, unicode, one folded line per Song incl. path) | 97 ms (fold+join) | +16 MB | 2–12 ms; `2lot` found (with custom fold) |
| MiniSearch 7.2 (`prefix`, `fuzzy:0.2`, boosts, AND, custom fold) | 1.85 s | +100 MB | `journee` 1.6 ms; **`jornee` 2.1 ms, found**; `kar` 15 ms; `kar mon` 18 ms; 1,000 discard+add 22 ms |
| Fuse.js 7.5 (`ignoreDiacritics`, `ignoreLocation`, weights) | 0.18 s | +60 MB | **`kar` 422 ms; `journee` 1,335 ms: fails the budget** |

**Folding check:** `"2LØT".normalize("NFKD")` with combining marks stripped still gives `2løt`. Only an explicit mapping (as in the JS bench) or Lucene/Tantivy ASCII folding turns it into `2lot`. `Journée → journee` works everywhere once diacritics are removed.

## Comparison

| | FTS5 unicode61 | FTS5 trigram | Tantivy | nucleo | uFuzzy | MiniSearch | Fuse.js |
|---|---|---|---|---|---|---|---|
| Prefix (as-you-type) | yes (`*`, prefix index) | substring ≥3 chars | yes | n/a (subsequence) | yes (substring) | yes | yes |
| Infix / subsequence | no | infix yes | via ngram tokenizer | subsequence | yes | no | yes |
| Typo tolerance | no | no | yes (Levenshtein ≤2) | no (gaps only) | 1 error/term | yes (relative edit distance) | yes |
| Field boosting | `bm25` weights | `bm25` weights | yes | no (single haystack) | manual | yes | yes |
| Diacritics | Latin yes; Ø/Æ/ß no | same | ASCII folding (incl. Ø) | Latin → ASCII | `latinize()` | via `processTerm` | `ignoreDiacritics` |
| CJK | prefix of run only | ≥3 char substrings | needs external tokenizer | yes | `unicode:true` | per-token | yes |
| Lives in the Library DB / transactional | **yes** | **yes** | no | no (RAM) | no (RAM) | no (RAM, serializable) | no |
| 100k query latency | 0.03–13 ms | 0.3–3 ms | 0.3–7 ms | 17–110 ms (1 thread) | 2–12 ms | 0.2–18 ms | 400–1,300 ms |

## Recommendation (all stacks)

1. **Index in SQLite FTS5 in the Library Database.** Use an external-content `unicode61 remove_diacritics 2` table with `prefix='1 2 3'` over app-folded copies of title, artist, album, genre, style and path. Rank with `bm25(t, 10, 8, 4, 2, 2, 1)` or similar. Rewrite user input into ANDed `"tok"*` terms, and quote tokens so FTS5 syntax characters in a query cannot break it. This keeps search transactional with Song edits (about 1.6 ms per Song update) and free on startup, with nothing to load into RAM.
2. **Add a trigram table** if users expect infix matches (`arimo` finding `Karimo`) and for CJK. Union its results below the word-prefix results. For queries under 3 characters, use only the unicode61 table.
3. **Fold in one shared function** used at index time and query time: NFKD, strip `\p{M}`, casefold, and the explicit map for ø/æ/ß/ł/đ/œ/þ. This is a single small, unit-testable module and should be defined once in the domain layer.
4. **Typo tolerance as a fallback**, not on every keystroke. When results come back empty (or under N), suggest corrections from `fts5vocab` terms by edit distance (for example, Levenshtein ≤1 for terms under 6 characters and ≤2 for longer ones). Adopt `spellfix1` only if the stack makes loadable extensions easy.
5. **Debounce rendering, not matching.** All the recommended paths sit well under 50 ms, so the remaining risk is UI work such as row virtualization and highlight rendering.

## Recommendation per stack

| Stack | Recommended | Notes |
|---|---|---|
| **Rust / Tauri** | FTS5 via `rusqlite` (`bundled` builds with `SQLITE_ENABLE_FTS5`, [build.rs](https://raw.githubusercontent.com/rusqlite/rusqlite/master/libsqlite3-sys/build.rs)) | Upgrade path: **Tantivy** with boosted prefix+fuzzy fields if built-in typo tolerance becomes a must-have (sub-ms queries, 8 MB index, but a second index to keep in sync). **nucleo** (threadpool) fits a file-path / command palette. |
| **Electron / TS** | FTS5 via **better-sqlite3** (bundled SQLite 3.54.1 with `SQLITE_ENABLE_FTS5`, [compilation.md](https://github.com/WiseLibs/better-sqlite3/blob/master/docs/compilation.md)) in the main or utility process | In-renderer alternative: **MiniSearch** (typo tolerance plus boosts built in; about 100 MB heap and about 1.9 s build at 100k, so serialize it or build off the UI thread) or **uFuzzy** (16 MB, no index, one error per term, no per-field boost). **Avoid Fuse.js** at this scale. |
| **Flutter** | FTS5 via `package:sqlite3` / drift. Bundled builds include FTS5 per the [package docs](https://pub.dev/documentation/sqlite3/latest/); verify with `PRAGMA compile_options` | I found no Dart-native fuzzy index of MiniSearch/Tantivy quality. If one is needed, call Tantivy through `flutter_rust_bridge`. |
| **Qt / C++** | FTS5 via the Qt `QSQLITE` driver. Its bundled SQLite defines `SQLITE_ENABLE_FTS5` ([qtbase CMakeLists](https://github.com/qt/qtbase/blob/dev/src/plugins/sqldrivers/sqlite/CMakeLists.txt)) unless `system_sqlite` is used | Typo fallback in C++ over `fts5vocab`. spellfix1 is easiest to add here (compile `spellfix.c` into the app). |
| **.NET / Avalonia** | FTS5 via `Microsoft.Data.Sqlite`. Its default `SQLitePCLRaw.bundle_e_sqlite3` "includes the FTS4, FTS5, JSON1, and R*Tree extensions" ([MS docs](https://learn.microsoft.com/dotnet/standard/data/sqlite/custom-versions)) | Lucene.NET 4.8 is still prerelease (`4.8.0-beta00018`, [NuGet](https://www.nuget.org/packages/Lucene.Net)), so it is not recommended as the primary path. |

**Always verify FTS5 at runtime.** Run `PRAGMA compile_options;` and look for `ENABLE_FTS5`, or create a test FTS5 table. A system SQLite (for example, Qt built with `system_sqlite`, or a Linux distro library) may lack it, may be too old for `remove_diacritics 2` (3.27+) or trigram (3.34+), or may lack contentless-delete (3.43+).

## Open questions

- Should the file path be searchable by default, or only through a `path:` prefix? Including it doubles the haystack and adds noisy hits (every folder name matches).
- Is "did you mean" acceptable as the typo UX, or must typo-tolerant hits appear inline? Inline hits would tip Rust/Tauri toward Tantivy and Electron toward MiniSearch.
- CJK: are 1 to 2 character queries (common for Chinese and Japanese artist names) important enough to justify a bigram index or a `LIKE` fallback?
