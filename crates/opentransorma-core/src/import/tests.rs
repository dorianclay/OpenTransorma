//! Import against real (generated) files in a real Library: staging never touches the
//! originals, edits go to the staged copy through the write guard, duplicates are
//! decided, the copy never overwrites, and imported files become Songs.

use std::path::{Path, PathBuf};

use super::*;
use crate::app_data::AppData;
use crate::library::Opened;
use crate::scan::{read_tags, scan};
use crate::tags::tests::tone;

struct Fixture {
    dir: tempfile::TempDir,
    app: AppData,
    music: PathBuf,
    /// Where the files to import come from, outside the Root Folder.
    outside: PathBuf,
    library: Library,
    device: Uuid,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let outside = dir.path().join("Downloads");
    std::fs::create_dir(&outside).unwrap();
    let library = Library::create(&app, &music).unwrap();
    Fixture {
        music: library.root_folder().to_owned(),
        outside: std::fs::canonicalize(&outside).unwrap(),
        library,
        app,
        device: Uuid::now_v7(),
        dir,
    }
}

/// A fake Trash: moves the file into `<temp>/Trash`.
fn trash_into(dir: &Path) -> impl Fn(&Path) -> io::Result<()> + '_ {
    move |path: &Path| {
        let trash = dir.join("Trash");
        std::fs::create_dir_all(&trash)?;
        std::fs::rename(path, trash.join(path.file_name().unwrap()))
    }
}

fn no_trash(_: &Path) -> io::Result<()> {
    Err(io::Error::other("no Trash here"))
}

impl Fixture {
    fn scan(&mut self) {
        scan(&mut self.library, self.device).unwrap();
        read_tags(&self.library, |_| {}).unwrap();
    }

    fn staging(&self) -> Staging {
        Staging::open(&self.app, self.library.id()).unwrap()
    }

    fn song(&self, rel_path: &str) -> Option<(SongId, Option<String>, String)> {
        self.library
            .conn()
            .query_row(
                "SELECT id, title, status FROM song WHERE rel_path = ?1",
                [rel_path],
                |r| {
                    Ok((
                        SongId(Uuid::from_slice(&r.get::<_, Vec<u8>>(0)?).unwrap()),
                        r.get(1)?,
                        r.get(2)?,
                    ))
                },
            )
            .optional_row()
    }

    fn song_count(&self) -> i64 {
        self.library
            .conn()
            .query_row("SELECT count(*) FROM song", [], |r| r.get(0))
            .unwrap()
    }

    /// Edits staged files as the app does: copy, plan, write through the guard, record.
    fn edit(&self, staging: &mut Staging, ids: &[Uuid], changes: Vec<FieldChange>) -> SongResult {
        let targets = staging.prepare_edit(ids).unwrap();
        let request = EditRequest {
            songs: ids.iter().map(|id| SongId(*id)).collect(),
            changes,
            ..EditRequest::default()
        };
        let plan = plan_staged_edit(&self.library, request, &targets).unwrap();
        let mut last = SongResult::Unchanged;
        for job in &plan.jobs {
            let outcome = job.write(plan.allow_downloads);
            last = staging.record_edit(job, outcome).unwrap().result;
        }
        last
    }
}

trait OptionalRow<T> {
    fn optional_row(self) -> Option<T>;
}

impl<T> OptionalRow<T> for rusqlite::Result<T> {
    fn optional_row(self) -> Option<T> {
        match self {
            Ok(v) => Some(v),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(e) => panic!("{e}"),
        }
    }
}

fn set(field: &str, value: &str) -> FieldChange {
    FieldChange::Set {
        field: field.into(),
        values: vec![value.into()],
        shown: None,
    }
}

fn title_of(path: &Path) -> Option<String> {
    crate::tags::read_file(path).unwrap().song_fields().title
}

#[test]
fn folders_are_searched_for_audio_and_nothing_is_written_to_them() {
    let f = fixture();
    let album = f.outside.join("Album");
    let a = tone("tone.mp3", &album, "01 A.mp3");
    let b = tone("tone.flac", &album.join("CD2"), "01 B.flac");
    tone("tone.ogg", &album.join(".hidden"), "x.ogg");
    std::fs::write(album.join("cover.jpg"), b"not audio").unwrap();
    std::fs::write(album.join(".DS_Store"), b"").unwrap();
    let inside = tone("tone.wav", &f.music, "already.wav");
    let before = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());

    let mut staging = f.staging();
    let report = staging
        .add_paths(&[album.clone(), inside], &f.music)
        .unwrap();
    assert_eq!(report.added.len(), 2);
    assert_eq!(report.not_audio, 1, "cover.jpg; hidden files are skipped");
    assert_eq!(report.in_root_folder, 1);
    let originals: Vec<_> = staging
        .files()
        .iter()
        .map(|f| f.original.clone().unwrap())
        .collect();
    assert_eq!(originals, [a.clone(), b.clone()]);

    // Staging the same files again adds nothing.
    let again = staging.add_paths(&[album], &f.music).unwrap();
    assert!(again.added.is_empty());
    assert_eq!(again.already, 2);

    assert_eq!(
        (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()),
        before
    );
    assert_eq!(
        f.song_count(),
        0,
        "nothing enters the Library before Import"
    );
}

#[test]
fn staged_files_are_listed_with_their_tags_gaps_and_format() {
    let f = fixture();
    let path = tone("tone.mp3", &f.outside, "01 Untitled.mp3");
    let mut staging = f.staging();
    staging.add_paths(&[path], &f.music).unwrap();

    let view = staging.view(&f.library).unwrap();
    assert!(!view.read_only);
    let [file] = view.files.as_slice() else {
        panic!("one file");
    };
    assert_eq!(file.name, "01 Untitled.mp3");
    assert_eq!(file.format, "MP3");
    assert!(file.duration_ms.is_some_and(|d| d > 0));
    assert!(file.gaps.contains(&"ARTIST".to_owned()), "{:?}", file.gaps);
    assert!(file.gaps.contains(&"TITLE".to_owned()));
    assert!(file.loose, "no Album");
    assert!(file.duplicates.is_empty());
    assert!(!file.edited && !file.original_gone);
}

#[test]
fn edits_go_to_a_staged_copy_through_the_write_guard_never_the_original() {
    let f = fixture();
    let original = tone("tone.mp3", &f.outside, "song.mp3");
    let before = std::fs::read(&original).unwrap();
    let mut staging = f.staging();
    let id = staging
        .add_paths(std::slice::from_ref(&original), &f.music)
        .unwrap()
        .added[0];

    let view = staging.editor_view(&f.library, &[id]).unwrap();
    assert_eq!(view.songs[0].rel_path, "song.mp3");
    assert!(view.fields.iter().any(|f| f.field == "TITLE"));

    let result = f.edit(
        &mut staging,
        &[id],
        vec![set("TITLE", "Staged"), set("ARTIST", "Somebody")],
    );
    assert_eq!(result, SongResult::Saved);
    assert_eq!(
        std::fs::read(&original).unwrap(),
        before,
        "the original is untouched"
    );
    let file = &staging.files()[0];
    let copy = staging.source(file).unwrap();
    assert_ne!(copy, original);
    assert!(copy.starts_with(f.app.dir()));
    assert_eq!(title_of(&copy).as_deref(), Some("Staged"));

    let shown = staging.view(&f.library).unwrap().files.remove(0);
    assert_eq!(shown.title.as_deref(), Some("Staged"));
    assert_eq!(shown.artist.as_deref(), Some("Somebody"));
    assert!(shown.edited);
    assert!(!shown.gaps.contains(&"ARTIST".to_owned()));
}

#[test]
fn staging_survives_a_restart_and_removing_deletes_only_the_copy() {
    let f = fixture();
    let original = tone("tone.flac", &f.outside, "keep.flac");
    let mut staging = f.staging();
    let id = staging
        .add_paths(std::slice::from_ref(&original), &f.music)
        .unwrap()
        .added[0];
    f.edit(&mut staging, &[id], vec![set("TITLE", "Kept")]);
    staging.set_duplicate(&[id], Duplicate::KeepBoth).unwrap();
    let copy = staging.source(&staging.files()[0]).unwrap();
    drop(staging);

    let mut reopened = f.staging();
    assert_eq!(reopened.files().len(), 1);
    assert_eq!(reopened.files()[0].duplicate, Duplicate::KeepBoth);
    assert_eq!(
        reopened.files()[0].read.fields().title.as_deref(),
        Some("Kept")
    );

    assert_eq!(reopened.remove(&[id]).unwrap(), 1);
    assert!(reopened.is_empty());
    assert!(!copy.exists());
    assert!(original.exists());
    assert!(f.staging().is_empty());
}

#[test]
fn import_copies_into_the_root_folder_and_the_copies_become_songs() {
    let mut f = fixture();
    let a = tone("tone.mp3", &f.outside, "a.mp3");
    let b = tone("tone.flac", &f.outside, "b.flac");
    let a_bytes = std::fs::read(&a).unwrap();
    let mut staging = f.staging();
    let ids = staging
        .add_paths(&[a.clone(), b.clone()], &f.music)
        .unwrap()
        .added;
    f.edit(
        &mut staging,
        &ids[..1],
        vec![set("TITLE", "Song A"), set("ALBUM", "Record")],
    );

    let folder = f.music.join("Imports");
    std::fs::create_dir(&folder).unwrap();
    let report = run_import(&f.library, f.device, &mut staging, Some(&folder), &no_trash).unwrap();
    assert_eq!(report.imported.len(), 2, "{report:?}");
    assert!(report.failed.is_empty() && report.skipped.is_empty());
    assert!(staging.is_empty(), "imported files leave staging");

    let (song, title, status) = f.song("Imports/a.mp3").unwrap();
    assert_eq!(
        (title.as_deref(), status.as_str()),
        (Some("Song A"), "present")
    );
    assert_eq!(report.imported[0].song, song);
    assert_eq!(report.imported[0].original.as_deref(), Some(a.as_path()));
    assert!(f.song("Imports/b.flac").is_some());
    assert_eq!(
        std::fs::read(&a).unwrap(),
        a_bytes,
        "the original is kept as it was"
    );
    assert_eq!(
        title_of(&f.music.join("Imports/a.mp3")).as_deref(),
        Some("Song A")
    );

    // Read like a scanned file: the Album exists, and searching finds it.
    let albums: i64 = f
        .library
        .conn()
        .query_row(
            "SELECT count(*) FROM album WHERE title = 'Record'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(albums, 1);
    // Prepared on the Import page, so not New in the Housekeeping Crate.
    let reviewed: bool = f
        .library
        .conn()
        .query_row(
            "SELECT reviewed_at IS NOT NULL FROM song WHERE id = ?1",
            [song.0.as_bytes()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(reviewed);

    // A rescan finds nothing new: the copies are the Songs.
    let before = f.song_count();
    f.scan();
    assert_eq!(f.song_count(), before);
}

#[test]
fn import_never_overwrites_a_file_or_takes_a_songs_name() {
    let mut f = fixture();
    tone("tone.wav", &f.music, "a.mp3"); // a file in the way (any contents)
    f.scan();
    std::fs::rename(f.music.join("a.mp3"), f.dir.path().join("gone.mp3")).unwrap();
    f.scan(); // a.mp3 is now a Missing Song: its name stays its own
    tone("tone.ogg", &f.music, "a (2).mp3"); // a file not yet scanned
    let in_the_way = std::fs::read(f.music.join("a (2).mp3")).unwrap();

    let mut staging = f.staging();
    let src = tone("tone.mp3", &f.outside, "a.mp3");
    staging.add_paths(&[src], &f.music).unwrap();
    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert_eq!(report.imported[0].rel_path, "a (3).mp3");
    assert_eq!(
        std::fs::read(f.music.join("a (2).mp3")).unwrap(),
        in_the_way
    );
    assert!(
        std::fs::read_dir(&f.music).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")),
        "no temporary file is left"
    );
}

#[test]
fn duplicates_are_skipped_by_default_or_kept_both() {
    let mut f = fixture();
    tone("tone.mp3", &f.music, "Library/old.mp3");
    f.scan();
    let (old, ..) = f.song("Library/old.mp3").unwrap();

    let mut staging = f.staging();
    let src = tone("tone.mp3", &f.outside, "new.mp3");
    let id = staging.add_paths(&[src], &f.music).unwrap().added[0];
    let view = staging.view(&f.library).unwrap();
    assert_eq!(view.files[0].duplicates.len(), 1);
    assert_eq!(view.files[0].duplicates[0].id, old);
    assert_eq!(view.files[0].duplicate, Duplicate::Skip);

    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert!(report.imported.is_empty());
    assert_eq!(report.skipped[0].reason, "Already in your library.");
    assert_eq!(staging.files().len(), 1, "a skipped file stays staged");

    staging.set_duplicate(&[id], Duplicate::KeepBoth).unwrap();
    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert_eq!(report.imported.len(), 1);
    assert!(!report.imported[0].replaced);
    assert_ne!(report.imported[0].song, old);
    assert_eq!(f.song("Library/old.mp3").unwrap().2, "present");
}

#[test]
fn replace_keeps_the_songs_id_and_playlist_entries_and_trashes_the_old_file() {
    let mut f = fixture();
    tone("tone.mp3", &f.music, "old.mp3");
    f.scan();
    let (old, ..) = f.song("old.mp3").unwrap();
    let playlist = crate::playlists::create_playlist(&f.library, None, "Mix", &[old]).unwrap();

    let mut staging = f.staging();
    let src = tone("tone.mp3", &f.outside, "old.mp3");
    let id = staging.add_paths(&[src], &f.music).unwrap().added[0];
    f.edit(&mut staging, &[id], vec![set("TITLE", "Better copy")]);
    staging.set_duplicate(&[id], Duplicate::Replace).unwrap();

    let report = run_import(
        &f.library,
        f.device,
        &mut staging,
        None,
        &trash_into(f.dir.path()),
    )
    .unwrap();
    let imported = &report.imported[0];
    assert!(imported.replaced);
    assert_eq!(imported.song, old, "the Song keeps its id");
    assert_eq!(
        imported.rel_path, "old.mp3",
        "and takes the old file's name"
    );
    assert!(
        f.dir.path().join("Trash/old.mp3").exists(),
        "the old file is in the Trash"
    );
    assert_eq!(
        title_of(&f.music.join("old.mp3")).as_deref(),
        Some("Better copy")
    );
    let (song, title, status) = f.song("old.mp3").unwrap();
    assert_eq!(
        (song, title.as_deref(), status.as_str()),
        (old, Some("Better copy"), "present")
    );
    assert_eq!(f.song_count(), 1);
    let entries: i64 = f
        .library
        .conn()
        .query_row(
            "SELECT count(*) FROM playlist_entry WHERE playlist_id = ?1 AND song_id = ?2",
            rusqlite::params![playlist.0.as_bytes(), old.0.as_bytes()],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(entries, 1, "its Playlist entry is kept");
}

#[test]
fn replace_keeps_both_when_the_old_file_cant_go_to_the_trash() {
    let mut f = fixture();
    tone("tone.mp3", &f.music, "old.mp3");
    f.scan();
    let mut staging = f.staging();
    let src = tone("tone.mp3", &f.outside, "new.mp3");
    let id = staging.add_paths(&[src], &f.music).unwrap().added[0];
    staging.set_duplicate(&[id], Duplicate::Replace).unwrap();
    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    let imported = &report.imported[0];
    assert!(!imported.replaced);
    assert!(imported.note.as_deref().unwrap().starts_with("Kept both"));
    assert!(f.music.join("old.mp3").exists());
    assert_eq!(f.song_count(), 2);
}

#[test]
fn files_that_cant_be_played_are_flagged_and_not_imported() {
    let f = fixture();
    let broken = f.outside.join("broken.mp3");
    std::fs::write(&broken, b"this is not an mp3 at all, just text").unwrap();
    let mut staging = f.staging();
    staging.add_paths(&[broken], &f.music).unwrap();
    let view = staging.view(&f.library).unwrap();
    assert!(view.files[0].problem.is_some());
    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert!(report.imported.is_empty());
    assert!(report.skipped[0].reason.starts_with("Can't be played."));
}

#[test]
fn a_file_whose_original_is_gone_is_skipped() {
    let f = fixture();
    let src = tone("tone.mp3", &f.outside, "soon-gone.mp3");
    let mut staging = f.staging();
    staging
        .add_paths(std::slice::from_ref(&src), &f.music)
        .unwrap();
    std::fs::remove_file(&src).unwrap();
    assert!(staging.view(&f.library).unwrap().files[0].original_gone);
    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert_eq!(
        report.skipped[0].reason,
        "Its original can no longer be found."
    );
}

#[test]
fn contents_without_a_path_are_staged_as_a_copy() {
    let f = fixture();
    let bytes = std::fs::read(tone("tone.ogg", &f.outside, "x.ogg")).unwrap();
    let mut staging = f.staging();
    let report = staging.add_contents("Dropped: song?.ogg", &bytes).unwrap();
    assert_eq!(report.added.len(), 1);
    let file = &staging.files()[0];
    assert_eq!(file.original, None);
    assert_eq!(file.name, "Dropped_ song_.ogg");
    assert!(file.copy.is_some());
    assert_eq!(
        staging.add_contents("notes.txt", b"hi").unwrap().not_audio,
        1
    );
}

#[test]
fn a_read_only_library_refuses_import_with_a_reason() {
    let mut f = fixture();
    f.scan();
    f.library.publish().unwrap();
    let other = AppData::at(f.dir.path().join("other")).with_device_name("Other");
    let Opened::LeaseHeld(held) = Library::open_folder(&other, &f.music).unwrap() else {
        panic!("the first device holds the lease");
    };
    let ro = held.open_read_only().unwrap();
    let mut staging = Staging::open(&other, ro.id()).unwrap();
    staging
        .add_paths(&[tone("tone.mp3", &f.outside, "a.mp3")], ro.root_folder())
        .unwrap();
    assert!(staging.view(&ro).unwrap().read_only);
    let refused = plan_import(&ro, &staging, None).unwrap_err();
    assert!(matches!(refused, ImportError::ReadOnly));
    assert!(refused.to_string().contains("read-only"));
}

#[test]
fn the_import_folder_must_be_a_visible_folder_of_the_root_folder() {
    let f = fixture();
    let staging = f.staging();
    assert!(matches!(
        plan_import(&f.library, &staging, Some(&f.outside)),
        Err(ImportError::NotInRootFolder(_))
    ));
    let hidden = f.music.join(".hidden");
    std::fs::create_dir(&hidden).unwrap();
    assert!(matches!(
        plan_import(&f.library, &staging, Some(&hidden)),
        Err(ImportError::HiddenFolder(_))
    ));
}

#[test]
fn a_destination_is_kept_per_file_and_takes_the_converted_extension() {
    let f = fixture();
    let mut staging = f.staging();
    let id = staging
        .add_paths(&[tone("tone.wav", &f.outside, "t.wav")], &f.music)
        .unwrap()
        .added[0];
    staging
        .set_destination(id, Some("Artist/Album/01 T.wav".into()))
        .unwrap();
    staging.set_convert_to(&[id], Some(KEEP.into())).unwrap();
    let plan = plan_import(&f.library, &staging, None).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "Artist/Album/01 T.wav");
    staging.set_convert_to(&[id], Some("flac".into())).unwrap();
    let plan = plan_import(&f.library, &staging, None).unwrap();
    assert_eq!(plan.jobs[0].rel_path(), "Artist/Album/01 T.flac");
    assert_eq!(plan.jobs[0].converts_to(), Some("FLAC"));
}

#[test]
fn uncompressed_files_are_stored_as_flac_by_default_with_their_tags() {
    let f = fixture();
    let original = tone("tone.wav", &f.outside, "t.wav");
    let before = std::fs::read(&original).unwrap();
    let mut staging = f.staging();
    let ids = staging
        .add_paths(
            &[original.clone(), tone("tone.mp3", &f.outside, "m.mp3")],
            &f.music,
        )
        .unwrap()
        .added;
    // An edit, so the Tags to carry over are in the staged copy.
    assert_eq!(
        f.edit(&mut staging, &ids[..1], vec![set("TITLE", "Converted")]),
        SongResult::Saved
    );

    let view = staging.view(&f.library).unwrap();
    assert_eq!(view.conversion, Conversion::default());
    assert!(view.formats.contains(&"flac".to_owned()));
    let wav = view.files.iter().find(|v| v.id == ids[0]).unwrap();
    assert!(wav.uncompressed);
    assert_eq!(wav.store_as, "flac");
    assert_eq!(wav.convert_to, None);
    assert!(wav.convert_options.contains(&"flac".to_owned()));
    let mp3 = view.files.iter().find(|v| v.id == ids[1]).unwrap();
    assert_eq!(mp3.store_as, KEEP);
    assert!(
        mp3.convert_options.is_empty(),
        "lossy files aren't converted"
    );

    let report = run_import(&f.library, f.device, &mut staging, None, &no_trash).unwrap();
    assert_eq!(report.imported.len(), 2, "{report:?}");
    let imported = report.imported.iter().find(|i| i.file == ids[0]).unwrap();
    assert_eq!(imported.rel_path, "t.flac");
    assert_eq!(imported.converted.as_deref(), Some("FLAC"));
    assert_eq!(imported.original.as_deref(), Some(original.as_path()));
    assert_eq!(
        report
            .imported
            .iter()
            .find(|i| i.file == ids[1])
            .unwrap()
            .rel_path,
        "m.mp3"
    );
    let (_, title, status) = f.song("t.flac").unwrap();
    assert_eq!(
        (title.as_deref(), status.as_str()),
        (Some("Converted"), "present")
    );
    let tags = crate::tags::read_file(&f.music.join("t.flac")).unwrap();
    assert_eq!(tags.properties.codec.as_deref(), Some("FLAC"));
    assert_eq!(
        std::fs::read(&original).unwrap(),
        before,
        "the original is untouched"
    );
}

#[test]
fn the_default_and_each_files_choice_decide_how_it_is_stored() {
    let f = fixture();
    let mut staging = f.staging();
    let ids = staging
        .add_paths(
            &[
                tone("tone.wav", &f.outside, "a.wav"),
                tone("tone.aiff", &f.outside, "b.aiff"),
                tone("tone.mp3", &f.outside, "c.mp3"),
            ],
            &f.music,
        )
        .unwrap()
        .added;
    staging
        .set_conversion(Conversion {
            uncompressed: KEEP.into(),
            aac_kbps: 192,
        })
        .unwrap();
    staging
        .set_convert_to(&ids[1..2], Some("flac".into()))
        .unwrap();
    staging
        .set_convert_to(&ids[2..], Some("flac".into()))
        .unwrap();
    assert!(matches!(
        staging.set_convert_to(&ids[..1], Some("ogg".into())),
        Err(ImportError::UnknownFormat(_))
    ));

    let plan = plan_import(&f.library, &staging, None).unwrap();
    let paths: Vec<&str> = plan.jobs.iter().map(ImportJob::rel_path).collect();
    assert_eq!(paths, ["a.wav", "b.flac"]);
    assert_eq!(plan.skipped.len(), 1);
    assert!(
        plan.skipped[0].reason.contains("lossless"),
        "{:?}",
        plan.skipped
    );

    // Staging keeps the choices.
    let staging = f.staging();
    assert_eq!(staging.conversion().aac_kbps, 192);
    assert_eq!(staging.files()[1].convert_to.as_deref(), Some("flac"));
}

#[test]
fn a_cancelled_conversion_leaves_the_file_staged_and_nothing_behind() {
    let f = fixture();
    let mut staging = f.staging();
    let id = staging
        .add_paths(&[tone("tone.wav", &f.outside, "t.wav")], &f.music)
        .unwrap()
        .added[0];
    let plan = plan_import(&f.library, &staging, None).unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let copied = plan.jobs[0].copy_with(
        &no_trash,
        crate::convert::Control {
            cancel: Some(&cancel),
            progress: None,
        },
    );
    let mut report = ImportReport::default();
    report.add(record_import(&f.library, f.device, &plan.jobs[0], copied).unwrap());
    assert!(report.cancelled);
    assert_eq!(report.skipped.len(), 1);
    assert!(report.imported.is_empty());
    assert_eq!(staging.files()[0].id, id);
    let left: Vec<_> = std::fs::read_dir(&f.music).unwrap().collect();
    assert!(left.is_empty(), "nothing is left in the Root Folder");
    assert_eq!(f.song_count(), 0);
}

#[test]
fn staged_files_of_one_album_are_looked_up_together() {
    let f = fixture();
    let mut staging = f.staging();
    let ids = staging
        .add_paths(
            &[
                tone("gapless-a.mp3", &f.outside, "1.mp3"),
                tone("gapless-b.mp3", &f.outside, "2.mp3"),
                tone("tone.flac", &f.outside, "loose.flac"),
            ],
            &f.music,
        )
        .unwrap()
        .added;
    f.edit(
        &mut staging,
        &ids[..2],
        vec![set("ALBUM", "Record"), set("ARTIST", "Band")],
    );
    let groups = staging.lookup_groups(&ids);
    assert_eq!(groups.len(), 2);
    let album = groups.iter().find(|g| g.album.is_some()).unwrap();
    assert_eq!(album.songs.len(), 2);
    assert_eq!(album.artist.as_deref(), Some("Band"));
    assert!(album.songs[0].missing.contains(&Field::Title));

    // What lookup found is kept with the file, and accepting it is an edit.
    let found = vec![SongOutcome {
        song: SongId(ids[0]),
        outcome: crate::lookup::Outcome::Matched,
        needs_discogs: false,
        suggestions: vec![crate::lookup::Suggested {
            field: Field::Title,
            values: vec!["Found".into()],
            source: Source::MusicBrainz,
            release_id: "r".into(),
            release_title: "Record".into(),
            confidence: 0.9,
            media_type: None,
        }],
    }];
    assert_eq!(staging.record_lookup(&found).unwrap(), 1);
    let (request, cover) = staging.accept(ids[0], &[Field::Title]).unwrap();
    assert_eq!(cover, None);
    assert_eq!(
        request.changes,
        vec![FieldChange::Set {
            field: "TITLE".into(),
            values: vec!["Found".into()],
            shown: None,
        }]
    );
    assert!(staging.files()[0].suggestions.is_empty());
}

#[test]
fn names_are_safe_and_numbered() {
    assert_eq!(safe_name("a/b\\c:d*e?.mp3"), "a_b_c_d_e_.mp3");
    assert_eq!(safe_name("  .hidden.mp3 "), "hidden.mp3");
    assert_eq!(safe_name(""), "Imported");
    assert_eq!(run::numbered_for_tests("Song.mp3", 1), "Song.mp3");
    assert_eq!(run::numbered_for_tests("Song.mp3", 2), "Song (2).mp3");
    assert_eq!(run::numbered_for_tests("Song", 3), "Song (3)");
}
