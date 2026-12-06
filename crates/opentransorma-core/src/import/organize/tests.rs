//! Organizing: patterns, valid names, and learning a Library's layout from generated
//! paths (several layouts, written out by hand here, never with the code under test).

use rusqlite::params;
use uuid::Uuid;

use super::learn::{CLEAR, Sample, learn_from};
use super::*;
use crate::app_data::AppData;
use crate::import::{ImportResult, Staging, plan_organized_import, record_import};
use crate::library::Library;
use crate::tags::tests::tone;

// ---- Patterns and names ------------------------------------------------------------------

fn values() -> Values {
    Values {
        album_artist: Some("Band".into()),
        artist: Some("Singer".into()),
        album: Some("Record".into()),
        title: Some("Song".into()),
        genre: Some("Rock".into()),
        year: Some(1999),
        track: Some(3),
        disc: None,
        compilation: false,
    }
}

fn naming() -> Naming {
    Naming {
        compilations: "Compilations".into(),
        replacements: BTreeMap::new(),
    }
}

fn path(template: &str, v: &Values) -> String {
    naming().path(&Template::parse(template).unwrap(), v)
}

#[test]
fn a_pattern_is_filled_with_tags() {
    let v = values();
    assert_eq!(path(FALLBACK_TEMPLATE, &v), "Band/Record/03 Song");
    assert_eq!(
        path(
            "{albumartist}/{Year} - {album}/{track} {artist} - {title}",
            &v
        ),
        "Band/1999 - Record/3 Singer - Song"
    );
    // Optional parts and empty folders drop out.
    let bare = Values {
        year: None,
        track: None,
        ..values()
    };
    assert_eq!(
        path(
            "{album artist}/{year}/[{year} - ]{album}/[{track:2} ]{title}",
            &bare
        ),
        "Band/Record/Song"
    );
    // The disc only shows on an Album with several discs (the caller says so).
    let disc = Values {
        disc: Some(2),
        ..values()
    };
    assert_eq!(
        path(
            "{album artist}/{album}/[Disc {disc}]/[[{disc}-]{track:2} ]{title}",
            &disc
        ),
        "Band/Record/Disc 2/2-03 Song"
    );
    assert_eq!(
        path(
            "{album artist}/{album}/[Disc {disc}]/[[{disc}-]{track:2} ]{title}",
            &v
        ),
        "Band/Record/03 Song"
    );
    // Compilations go in the compilations folder; missing values have stand-ins.
    let comp = Values {
        compilation: true,
        album_artist: None,
        ..values()
    };
    assert_eq!(
        path(FALLBACK_TEMPLATE, &comp),
        "Compilations/Record/03 Song"
    );
    assert_eq!(
        path(FALLBACK_TEMPLATE, &Values::default()),
        "Unknown Artist/Unknown Album/Untitled"
    );
    // Escaped brackets are text.
    assert_eq!(
        path("\\[{year}\\] {album}/{title}", &v),
        "[1999] Record/Song"
    );
}

#[test]
fn a_pattern_that_cant_be_used_is_refused_with_a_reason() {
    use PatternError::*;
    let err = |t: &str| Template::parse(t).unwrap_err();
    assert_eq!(err(""), Empty);
    assert_eq!(err("{album}/{name}"), UnknownField("name".into()));
    assert_eq!(err("{album"), UnclosedField);
    assert_eq!(err("{album}]/{title}"), Unopened);
    assert_eq!(err("[{album}/{title}"), FolderInOptional);
    assert_eq!(err("[{album}"), UnclosedOptional);
    assert_eq!(err("{album}: {title}"), InvalidCharacter(':'));
    assert_eq!(err("{album}//{title}"), EmptyFolder);
    assert_eq!(err("../{title}"), EmptyFolder);
    assert_eq!(err("{album}/Song"), NoFieldInFileName);
    assert!(err("{nope}").to_string().contains("album artist, artist"));
    // Leading and trailing slashes are fine.
    assert!(Template::parse("/{album}/{title}/").is_ok());
}

#[test]
fn names_are_valid_on_every_system() {
    let max = MAX_FOLDER_BYTES;
    assert_eq!(clean_component("AC/DC: Live?", max), "AC_DC_ Live_");
    assert_eq!(clean_component("Vol. 2...", max), "Vol. 2");
    assert_eq!(clean_component("  .hidden ", max), "hidden");
    assert_eq!(clean_component("CON", max), "CON_");
    assert_eq!(clean_component("lpt1.live", max), "lpt1_.live");
    assert_eq!(clean_component("Console", max), "Console");
    assert_eq!(clean_component("a\u{0}b\tc", max), "abc");
    assert_eq!(clean_component("...", max), "");
    let long = "é".repeat(200);
    let cut = clean_component(&long, MAX_FILE_BYTES);
    assert!(cut.len() <= MAX_FILE_BYTES && cut.chars().all(|c| c == 'é'));

    // Tag values are cleaned as the pattern's replacements say.
    let mut n = naming();
    n.replacements.insert('?', String::new());
    let v = Values {
        title: Some("Why? / Why not".into()),
        album: Some("CON".into()),
        ..values()
    };
    assert_eq!(
        n.path(&Template::parse(FALLBACK_TEMPLATE).unwrap(), &v),
        "Band/CON_/03 Why _ Why not"
    );
}

#[test]
fn a_typed_destination_is_cleaned_and_keeps_its_extension() {
    let clean = |d: &str| clean_destination(d, "mp3").unwrap();
    assert_eq!(
        clean("Band/Record/01 Song"),
        Some("Band/Record/01 Song.mp3".into())
    );
    assert_eq!(
        clean("/Band//Record/01 Song.MP3"),
        Some("Band/Record/01 Song.mp3".into())
    );
    assert_eq!(
        clean("Band\\Live: 1999.\\x?"),
        Some("Band/Live_ 1999/x_.mp3".into())
    );
    assert_eq!(clean("  "), None);
    assert!(clean_destination("../x", "mp3").is_err());
}

#[test]
fn the_pattern_is_described_in_words() {
    let t = Template::parse(
        "{album artist}/[{year} - ]{album}/[Disc {disc}]/[[{disc}-]{track:2} ]{title}",
    )
    .unwrap();
    assert_eq!(
        t.words("Compilations"),
        "Folders: album artist › year and album › disc number (multi-disc albums only). \
         File names: disc number (multi-disc albums only), track number and title. \
         Compilations go in “Compilations”."
    );
    assert_eq!(
        Template::parse("{artist} - {title}").unwrap().words("x"),
        "No folders. File names: artist and title."
    );
}

// ---- Learning from generated layouts -----------------------------------------------------

/// A generated Library: albums of several artists, a two-disc album, a compilation, Tags
/// with characters some system refuses, and loose tracks with no Album.
struct Song {
    v: Values,
    /// The Album has several discs.
    multi: bool,
}

fn library_songs() -> Vec<Song> {
    let mut out = Vec::new();
    let albums: &[(&str, &str, i64, usize)] = &[
        ("Alpha", "First Light", 2001, 9),
        ("Beta Band", "Second: The Sequel", 2003, 7),
        ("AC/DC", "Live?", 1992, 6),
        ("Delta", "Fourth", 2010, 8),
        ("Echo", "Fifth", 2015, 5),
    ];
    for (artist, album, year, n) in albums {
        for t in 1..=*n {
            out.push(Song {
                v: Values {
                    album_artist: Some((*artist).into()),
                    artist: Some((*artist).into()),
                    album: Some((*album).into()),
                    title: Some(format!("Track {t} of {album}")),
                    genre: Some("Rock".into()),
                    year: Some(*year),
                    track: Some(t as i64),
                    disc: None,
                    compilation: false,
                },
                multi: false,
            });
        }
    }
    for disc in 1..=2 {
        for t in 1..=6 {
            out.push(Song {
                v: Values {
                    album_artist: Some("Foxtrot".into()),
                    artist: Some("Foxtrot".into()),
                    album: Some("Double".into()),
                    title: Some(format!("Side {disc} Song {t}")),
                    genre: Some("Jazz".into()),
                    year: Some(2005),
                    track: Some(t),
                    disc: Some(disc),
                    compilation: false,
                },
                multi: true,
            });
        }
    }
    for t in 1..=6 {
        out.push(Song {
            v: Values {
                album_artist: Some("Various Artists".into()),
                artist: Some(format!("Guest {t}")),
                album: Some("Hits".into()),
                title: Some(format!("Hit {t}")),
                genre: Some("Pop".into()),
                year: Some(2020),
                track: Some(t),
                disc: None,
                compilation: true,
            },
            multi: false,
        });
    }
    out
}

fn samples(songs: &[Song], layout: impl Fn(&Values, bool) -> String) -> Vec<Sample> {
    songs
        .iter()
        .map(|s| {
            let mut v = s.v.clone();
            if !s.multi {
                v.disc = None;
            }
            Sample {
                rel_path: layout(&s.v, s.multi),
                values: v,
            }
        })
        .collect()
}

fn t(v: &Values) -> u32 {
    v.track.unwrap() as u32
}

fn s(x: &Option<String>) -> &str {
    x.as_deref().unwrap()
}

/// iTunes / Music.app: `Album Artist/Album/D-NN Title.ext`, compilations in
/// "Compilations", `:`, `/`, `?` → `_`.
fn itunes(v: &Values, multi: bool) -> String {
    let fix = |x: &str| x.replace([':', '/', '?'], "_");
    let by = if v.compilation {
        "Compilations".to_owned()
    } else {
        fix(s(&v.album_artist))
    };
    let disc = if multi {
        format!("{}-", v.disc.unwrap())
    } else {
        String::new()
    };
    format!(
        "{by}/{}/{disc}{:02} {}.m4a",
        fix(s(&v.album)),
        t(v),
        fix(s(&v.title))
    )
}

#[test]
fn learns_an_itunes_style_library() {
    let learned = learn_from(&samples(&library_songs(), itunes));
    assert!(learned.clear, "{learned:?}");
    assert_eq!(
        learned.pattern.template,
        "{album artist}/{album}/[[{disc}-]{track:2} ]{title}"
    );
    assert_eq!(learned.pattern.compilations, "Compilations");
    assert!(learned.pattern.replacements.is_empty(), "_ is the default");
    assert_eq!(learned.explained, learned.checked);
    assert!((learned.confidence - 1.0).abs() < 1e-9);
}

/// Picard-like: `Album Artist/Year - Album/Disc N/NN - Title.ext` under a "Music" folder,
/// compilations under "Various Artists", `?` dropped, `:` → ` -`, `/` → `-`.
fn picard(v: &Values, multi: bool) -> String {
    let fix = |x: &str| x.replace('?', "").replace(':', " -").replace('/', "-");
    let disc = if multi {
        format!("Disc {}/", v.disc.unwrap())
    } else {
        String::new()
    };
    format!(
        "Music/{}/{} - {}/{disc}{:02} - {}.flac",
        fix(s(&v.album_artist)),
        v.year.unwrap(),
        fix(s(&v.album)),
        t(v),
        fix(s(&v.title))
    )
}

#[test]
fn learns_year_folders_disc_folders_a_prefix_and_replacements() {
    let learned = learn_from(&samples(&library_songs(), picard));
    assert!(learned.clear, "{learned:?}");
    assert_eq!(
        learned.pattern.template,
        "Music/{album artist}/[{year} - ]{album}/[Disc {disc}]/[{track:2} - ]{title}"
    );
    assert_eq!(learned.pattern.compilations, "Various Artists");
    assert_eq!(
        learned.pattern.replacements.get("?").map(String::as_str),
        Some("")
    );
    assert_eq!(
        learned.pattern.replacements.get(":").map(String::as_str),
        Some(" -")
    );
    assert_eq!(
        learned.pattern.replacements.get("/").map(String::as_str),
        Some("-")
    );
    // What it learned gives the same paths.
    let naming = Naming {
        compilations: learned.pattern.compilations.clone(),
        replacements: learned
            .pattern
            .replacements
            .iter()
            .map(|(k, v)| (k.chars().next().unwrap(), v.clone()))
            .collect(),
    };
    let template = Template::parse(&learned.pattern.template).unwrap();
    for song in samples(&library_songs(), picard) {
        let stem = song.rel_path.rsplit_once('.').unwrap().0;
        assert_eq!(naming.path(&template, &song.values), stem);
    }
}

#[test]
fn learns_genre_and_artist_folders_with_artist_title_names() {
    let layout = |v: &Values, _: bool| {
        format!(
            "{}/{}/{}/{} - {}.mp3",
            s(&v.genre),
            s(&v.artist).replace('/', "_"),
            s(&v.album).replace([':', '?'], "_"),
            s(&v.artist).replace('/', "_"),
            s(&v.title).replace([':', '?'], "_")
        )
    };
    let learned = learn_from(&samples(&library_songs(), layout));
    assert!(learned.clear, "{learned:?}");
    assert_eq!(
        learned.pattern.template,
        "{genre}/{artist}/{album}/{artist} - {title}"
    );
}

#[test]
fn learns_a_flat_folder() {
    let layout = |v: &Values, _: bool| {
        format!(
            "Downloads/Songs/{} - {}.mp3",
            s(&v.artist).replace('/', "_"),
            s(&v.title).replace([':', '?'], "_")
        )
    };
    let learned = learn_from(&samples(&library_songs(), layout));
    assert_eq!(
        learned.pattern.template,
        "Downloads/Songs/{artist} - {title}"
    );
}

#[test]
fn falls_back_when_no_pattern_is_clear() {
    // Every Song somewhere else, named by an id: nothing explains them.
    let songs = library_songs();
    let messy = samples(&songs, |_, _| format!("dump/{}.mp3", Uuid::new_v4()));
    let learned = learn_from(&messy);
    assert!(!learned.clear);
    assert_eq!(learned.pattern.template, FALLBACK_TEMPLATE);
    assert_eq!(learned.explained, 0);

    // Half one layout, half another, a third noise: neither has a majority.
    let mut mixed = samples(&songs, itunes);
    let n = mixed.len();
    for (i, song) in mixed.iter_mut().enumerate() {
        if i % 3 == 1 {
            song.rel_path = picard(&songs[i].v, songs[i].multi);
        } else if i % 3 == 2 {
            song.rel_path = format!("x/{i}.mp3");
        }
    }
    let learned = learn_from(&mixed);
    assert!(learned.confidence < CLEAR, "{} of {n}", learned.explained);
    assert_eq!(learned.pattern.template, FALLBACK_TEMPLATE);

    // Too few Songs say nothing.
    let few = samples(&songs[..3], itunes);
    assert!(!learn_from(&few).clear);
    assert!(!learn_from(&[]).clear);
}

#[test]
fn a_learned_pattern_tolerates_some_songs_elsewhere() {
    let songs = library_songs();
    let mut paths = samples(&songs, itunes);
    for song in paths.iter_mut().step_by(5) {
        song.rel_path = format!("Unsorted/{}.mp3", Uuid::new_v4());
    }
    let learned = learn_from(&paths);
    assert!(learned.clear);
    assert!(learned.confidence > 0.7 && learned.confidence < 0.9);
    assert_eq!(
        learned.pattern.template,
        "{album artist}/{album}/[[{disc}-]{track:2} ]{title}"
    );
}

// ---- The Library: learning from its Songs, and organizing an Import ----------------------

struct Lib {
    _dir: tempfile::TempDir,
    app: AppData,
    library: Library,
    outside: std::path::PathBuf,
}

fn lib() -> Lib {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let outside = dir.path().join("Downloads");
    std::fs::create_dir(&outside).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Lib {
        outside: std::fs::canonicalize(outside).unwrap(),
        _dir: dir,
        app,
        library,
    }
}

/// Adds Songs whose Tags were read, without files, as the scan records them.
fn insert(library: &Library, songs: &[Sample]) {
    let tx = library.conn().unchecked_transaction().unwrap();
    {
        let mut song = tx
            .prepare(
                "INSERT INTO song (id, root_folder_id, rel_path, tags_state, first_seen_at,
                                   last_seen_at, title, album, album_artist, year, track_no,
                                   disc_no, is_compilation, album_key)
                 VALUES (?1, 1, ?2, 'read', 0, 0, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )
            .unwrap();
        let mut tag = tx
            .prepare("INSERT INTO tag (song_id, field, ord, value) VALUES (?1, ?2, 0, ?3)")
            .unwrap();
        for s in songs {
            let id = Uuid::now_v7();
            let v = &s.values;
            song.execute(params![
                id.as_bytes(),
                s.rel_path,
                v.title,
                v.album,
                v.album_artist,
                v.year,
                v.track,
                v.disc,
                v.compilation,
                file_album_key(v),
            ])
            .unwrap();
            for (field, value) in [("ARTIST", &v.artist), ("GENRE", &v.genre)] {
                if let Some(value) = value {
                    tag.execute(params![id.as_bytes(), field, value]).unwrap();
                }
            }
        }
    }
    tx.commit().unwrap();
}

fn edit(l: &Lib, staging: &mut Staging, id: Uuid, tags: &[(&str, &str)]) {
    use crate::queue::SongId;
    use crate::tag_editor::{EditRequest, FieldChange};
    let targets = staging.prepare_edit(&[id]).unwrap();
    let request = EditRequest {
        songs: vec![SongId(id)],
        changes: tags
            .iter()
            .map(|(f, v)| FieldChange::Set {
                field: (*f).into(),
                values: vec![(*v).into()],
                shown: None,
            })
            .collect(),
        ..EditRequest::default()
    };
    let plan = crate::import::plan_staged_edit(&l.library, request, &targets).unwrap();
    for job in &plan.jobs {
        let outcome = job.write(plan.allow_downloads);
        staging.record_edit(job, outcome).unwrap();
    }
}

#[test]
fn the_library_s_songs_teach_the_pattern_and_staged_files_follow_it() {
    let l = lib();
    insert(&l.library, &samples(&library_songs(), itunes));
    let learned = learn(&l.library).unwrap();
    assert!(learned.clear);
    assert_eq!(
        learned.pattern.template,
        "{album artist}/{album}/[[{disc}-]{track:2} ]{title}"
    );

    let mut staging = Staging::open(&l.app, l.library.id()).unwrap();
    let report = staging
        .add_paths(
            &[
                tone("tone.mp3", &l.outside, "a.mp3"),
                tone("tone.flac", &l.outside, "b.flac"),
                tone("tone.mp3", &l.outside, "c.mp3"),
            ],
            l.library.root_folder(),
        )
        .unwrap();
    let [a, b, c] = report.added[..] else {
        panic!("three files")
    };
    edit(
        &l,
        &mut staging,
        a,
        &[
            ("TITLE", "New: Song"),
            ("ARTIST", "Alpha"),
            ("ALBUM", "Later"),
            ("TRACKNUMBER", "4"),
        ],
    );
    // Disc 1 of the Library's two-disc Album: the Library's disc 2 says it has two.
    edit(
        &l,
        &mut staging,
        b,
        &[
            ("TITLE", "Bonus"),
            ("ALBUMARTIST", "Foxtrot"),
            ("ALBUM", "Double"),
            ("TRACKNUMBER", "7"),
            ("DISCNUMBER", "1"),
        ],
    );

    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.pattern.source, PatternSource::Learned);
    assert!(
        view.pattern.words.contains("album artist › album"),
        "{}",
        view.pattern.words
    );
    let planned: Vec<&str> = view.files.iter().map(|f| f.planned.as_str()).collect();
    assert_eq!(
        planned,
        [
            "Alpha/Later/04 New_ Song.mp3",
            "Foxtrot/Double/1-07 Bonus.flac",
            "Unknown Artist/Unknown Album/c.mp3",
        ]
    );

    // Tags changed: the destination follows. That name is a file's already: Import
    // would add " (2)", and the preview says so.
    let taken = l
        .library
        .root_folder()
        .join("Compilations/Hits/01 Hit 1.mp3");
    std::fs::create_dir_all(taken.parent().unwrap()).unwrap();
    std::fs::write(&taken, b"someone else's").unwrap();
    edit(
        &l,
        &mut staging,
        c,
        &[
            ("TITLE", "Hit 1"),
            ("ALBUM", "Hits"),
            ("ARTIST", "Guest 1"),
            ("COMPILATION", "1"),
            ("TRACKNUMBER", "1"),
        ],
    );
    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.files[2].planned, "Compilations/Hits/01 Hit 1 (2).mp3");
    assert!(view.files[2].renamed);

    // A destination typed for one file wins.
    staging
        .set_destination(a, Some("Mine/My Song".into()))
        .unwrap();
    assert_eq!(
        staging.view(&l.library).unwrap().files[0].planned,
        "Mine/My Song.mp3"
    );

    // Import puts each file there.
    let plan = plan_organized_import(&l.library, &staging).unwrap();
    let device = Uuid::now_v7();
    let mut placed = Vec::new();
    for job in &plan.jobs {
        let result = record_import(
            &l.library,
            device,
            job,
            job.copy(&|_: &std::path::Path| Ok(())),
        )
        .unwrap();
        let ImportResult::Imported(done) = result else {
            panic!("{result:?}")
        };
        assert!(l.library.root_folder().join(&done.rel_path).is_file());
        placed.push(done.rel_path);
    }
    assert_eq!(
        placed,
        [
            "Mine/My Song.mp3",
            "Foxtrot/Double/1-07 Bonus.flac",
            "Compilations/Hits/01 Hit 1 (2).mp3",
        ]
    );
}

#[test]
fn a_converted_file_is_previewed_and_imported_under_its_new_extension() {
    let l = lib();
    insert(&l.library, &samples(&library_songs(), itunes));
    let mut staging = Staging::open(&l.app, l.library.id()).unwrap();
    let id = staging
        .add_paths(
            &[tone("tone.wav", &l.outside, "w.wav")],
            l.library.root_folder(),
        )
        .unwrap()
        .added[0];
    edit(
        &l,
        &mut staging,
        id,
        &[
            ("TITLE", "Song"),
            ("ALBUMARTIST", "Alpha"),
            ("ALBUM", "Later"),
            ("TRACKNUMBER", "4"),
        ],
    );
    // A WAV is stored as FLAC by default: the preview has the FLAC's name.
    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.files[0].store_as, "flac");
    assert_eq!(view.files[0].planned, "Alpha/Later/04 Song.flac");

    // Only a file with the converted name is in the way, and " (2)" goes before it.
    let folder = l.library.root_folder().join("Alpha/Later");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("04 Song.wav"), b"not in the way").unwrap();
    assert_eq!(
        staging.view(&l.library).unwrap().files[0].planned,
        "Alpha/Later/04 Song.flac"
    );
    std::fs::write(folder.join("04 Song.flac"), b"in the way").unwrap();
    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.files[0].planned, "Alpha/Later/04 Song (2).flac");
    assert!(view.files[0].renamed);

    // Import puts it where the preview said, organized or in one folder.
    let plan = plan_organized_import(&l.library, &staging).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "Alpha/Later/04 Song.flac");
    let plan = crate::import::plan_import(&l.library, &staging, None).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "w.flac");

    // Kept as WAV: the preview and Import keep the extension.
    staging
        .set_convert_to(&[id], Some(crate::import::KEEP.into()))
        .unwrap();
    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.files[0].planned, "Alpha/Later/04 Song (2).wav");
    let plan = plan_organized_import(&l.library, &staging).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "Alpha/Later/04 Song.wav");

    // A typed destination takes the new extension too.
    staging.set_convert_to(&[id], None).unwrap();
    staging
        .set_destination(id, Some("Mine/My Song.wav".into()))
        .unwrap();
    assert_eq!(
        staging.view(&l.library).unwrap().files[0].planned,
        "Mine/My Song.flac"
    );
    let plan = plan_organized_import(&l.library, &staging).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "Mine/My Song.flac");
    let device = Uuid::now_v7();
    let job = &plan.jobs[0];
    let result = record_import(
        &l.library,
        device,
        job,
        job.copy(&|_: &std::path::Path| Ok(())),
    )
    .unwrap();
    let ImportResult::Imported(done) = result else {
        panic!("{result:?}")
    };
    assert_eq!(done.rel_path, "Mine/My Song.flac");
    assert!(l.library.root_folder().join(&done.rel_path).is_file());
}

#[test]
fn the_user_s_own_pattern_is_kept_per_library() {
    let l = lib();
    insert(&l.library, &samples(&library_songs(), picard));
    let mut staging = Staging::open(&l.app, l.library.id()).unwrap();
    let id = staging
        .add_paths(
            &[tone("tone.mp3", &l.outside, "x.mp3")],
            l.library.root_folder(),
        )
        .unwrap()
        .added[0];
    edit(
        &l,
        &mut staging,
        id,
        &[
            ("TITLE", "Why?"),
            ("ARTIST", "Band"),
            ("ALBUM", "Record"),
            ("DATE", "2024"),
        ],
    );
    assert_eq!(
        staging.view(&l.library).unwrap().files[0].planned,
        "Music/Band/2024 - Record/Why.mp3",
        "the learned replacement drops ?"
    );

    assert!(matches!(
        staging.set_pattern(&l.library, Some("{album}/{nope}"), None),
        Err(crate::import::ImportError::Pattern(
            PatternError::UnknownField(_)
        ))
    ));
    staging
        .set_pattern(&l.library, Some("{artist}/{year}/{title}"), Some("Mixes"))
        .unwrap();
    let again = Staging::open(&l.app, l.library.id()).unwrap();
    let view = again.view(&l.library).unwrap();
    assert_eq!(view.pattern.source, PatternSource::Custom);
    assert_eq!(view.pattern.template, "{artist}/{year}/{title}");
    assert_eq!(view.pattern.compilations, "Mixes");
    assert_eq!(
        view.pattern.learned_template,
        "Music/{album artist}/[{year} - ]{album}/[Disc {disc}]/[{track:2} - ]{title}"
    );
    assert_eq!(view.files[0].planned, "Band/2024/Why.mp3");

    again.set_pattern(&l.library, None, None).unwrap();
    assert_eq!(
        again.view(&l.library).unwrap().pattern.source,
        PatternSource::Learned
    );
}

#[test]
fn an_empty_library_uses_the_fallback() {
    let l = lib();
    let staging = Staging::open(&l.app, l.library.id()).unwrap();
    let view = staging.view(&l.library).unwrap();
    assert_eq!(view.pattern.source, PatternSource::Fallback);
    assert_eq!(view.pattern.template, FALLBACK_TEMPLATE);
    assert_eq!(view.pattern.checked, 0);
}

/// `cargo test -p opentransorma-core --release -- --ignored learning_is_fast --nocapture`
#[test]
#[ignore = "timing: 100k Songs"]
fn learning_is_fast_on_a_large_library() {
    let l = lib();
    let songs = library_songs();
    let mut many = Vec::with_capacity(100_000);
    let mut i = 0;
    while many.len() < 100_000 {
        for mut song in samples(&songs, itunes) {
            // Each copy its own Album, so the Library looks like 100k real Songs.
            song.values.album = song.values.album.map(|a| format!("{a} {i}"));
            song.rel_path = itunes(&song.values, song.values.disc.is_some());
            many.push(song);
        }
        i += 1;
    }
    many.truncate(100_000);
    insert(&l.library, &many);

    let started = std::time::Instant::now();
    let learned = learn(&l.library).unwrap();
    let learning = started.elapsed();
    assert!(learned.clear);
    assert_eq!(learned.checked, super::learn::SAMPLE);

    let staging = Staging::open(&l.app, l.library.id()).unwrap();
    let started = std::time::Instant::now();
    staging.view(&l.library).unwrap();
    let first_view = started.elapsed();
    let started = std::time::Instant::now();
    staging.view(&l.library).unwrap();
    let next_view = started.elapsed();
    println!("learning: {learning:?}; first view: {first_view:?}; next view: {next_view:?}");
    assert!(learning.as_secs_f64() < 2.0, "{learning:?}");
}
