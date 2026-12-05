//! One test (or more) per rule of docs/spec/playlists.md that the core carries.

use std::path::PathBuf;

use rusqlite::params;
use uuid::Uuid;

use super::*;
use crate::app_data::AppData;
use crate::library::{LibraryError, Opened};
use crate::queue::SongId;

struct Fixture {
    dir: tempfile::TempDir,
    library: Library,
    /// Song ids by number: `s[1]` is `1.mp3`, by "Artist 1", titled "Title 1".
    s: Vec<SongId>,
}

/// A Library with `n` Songs, `1.mp3` … `n.mp3` (index 0 is unused).
fn fixture(n: usize) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let app = AppData::at(dir.path().join("app-data"));
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let library = Library::create(&app, &music).unwrap();
    let mut s = vec![SongId(Uuid::nil())];
    for i in 1..=n {
        let id = Uuid::now_v7();
        library
            .conn()
            .execute(
                "INSERT INTO song (id, root_folder_id, rel_path, title, album, duration_ms,
                                   first_seen_at, last_seen_at)
                 VALUES (?1, 1, ?2, ?3, ?4, ?5, 0, 0)",
                params![
                    id.as_bytes(),
                    format!("{i}.mp3"),
                    format!("Title {i}"),
                    format!("Album {}", 10 - i),
                    (i as i64) * 61_000,
                ],
            )
            .unwrap();
        library
            .conn()
            .execute(
                "INSERT INTO tag (song_id, field, ord, value) VALUES (?1, 'ARTIST', 0, ?2)",
                params![id.as_bytes(), format!("Artist {i}")],
            )
            .unwrap();
        s.push(SongId(id));
    }
    Fixture { dir, library, s }
}

impl Fixture {
    fn songs(&self, numbers: &[usize]) -> Vec<SongId> {
        numbers.iter().map(|&n| self.s[n]).collect()
    }

    /// The Song numbers of a Playlist, in hand order.
    fn numbers(&self, id: PlaylistId) -> Vec<usize> {
        self.shown(id, None)
    }

    fn shown(&self, id: PlaylistId, sort: Option<Sort>) -> Vec<usize> {
        playlist(&self.library, id, sort)
            .unwrap()
            .entries
            .iter()
            .map(|e| self.s.iter().position(|s| *s == e.song.id).unwrap())
            .collect()
    }

    fn playlist(&self, folder: Option<FolderId>, name: &str, songs: &[usize]) -> PlaylistId {
        create_playlist(&self.library, folder, name, &self.songs(songs)).unwrap()
    }

    fn folder(&self, parent: Option<FolderId>, name: &str) -> FolderId {
        create_folder(&self.library, parent, name).unwrap()
    }

    fn music(&self) -> PathBuf {
        self.library.root_folder().to_owned()
    }
}

/// The sidebar as indented names, folders marked with `/`.
fn outline(library: &Library) -> Vec<String> {
    fn walk(nodes: &[Node], depth: usize, out: &mut Vec<String>) {
        for node in nodes {
            match node {
                Node::Folder { name, children, .. } => {
                    out.push(format!("{}{name}/", "  ".repeat(depth)));
                    walk(children, depth + 1, out);
                }
                Node::Playlist { name, .. } => out.push(format!("{}{name}", "  ".repeat(depth))),
            }
        }
    }
    let mut out = Vec::new();
    walk(&tree(library).unwrap(), 0, &mut out);
    out
}

// ---- Structure ----

#[test]
fn folders_nest_to_any_depth_with_folders_before_playlists() {
    let f = fixture(0);
    let a = f.folder(None, "A");
    let b = f.folder(Some(a), "B");
    let c = f.folder(Some(b), "C");
    f.playlist(Some(c), "Deep", &[]);
    f.playlist(Some(a), "In A", &[]);
    f.playlist(None, "Top", &[]);
    f.folder(None, "Z");

    assert_eq!(
        outline(&f.library),
        ["A/", "  B/", "    C/", "      Deep", "  In A", "Z/", "Top"]
    );
}

#[test]
fn every_playlist_kind_is_manual_and_counts_its_entries() {
    let f = fixture(2);
    f.playlist(None, "Mix", &[1, 2, 1]);
    let nodes = tree(&f.library).unwrap();
    assert!(matches!(
        &nodes[0],
        Node::Playlist { kind, songs: 3, imported: false, .. } if kind == "manual"
    ));
}

#[test]
fn names_are_trimmed_and_cant_be_empty() {
    let f = fixture(0);
    assert!(matches!(
        create_playlist(&f.library, None, "  ", &[]),
        Err(PlaylistError::EmptyName)
    ));
    let id = f.playlist(None, "  Mix ", &[]);
    rename_playlist(&f.library, id, " Road trip ").unwrap();
    let folder = f.folder(None, "Old");
    rename_folder(&f.library, folder, "New").unwrap();
    assert_eq!(outline(&f.library), ["New/", "Road trip"]);
}

#[test]
fn moving_gives_one_parent_and_a_place_among_siblings() {
    let f = fixture(0);
    let a = f.folder(None, "A");
    let b = f.folder(None, "B");
    let one = f.playlist(None, "1", &[]);
    f.playlist(Some(a), "2", &[]);
    f.playlist(Some(a), "3", &[]);

    move_playlist(&f.library, one, Some(a), 1).unwrap();
    move_folder(&f.library, b, Some(a), 0).unwrap();
    assert_eq!(outline(&f.library), ["A/", "  B/", "  2", "  1", "  3"]);

    move_folder(&f.library, b, None, 99).unwrap();
    move_playlist(&f.library, one, None, 0).unwrap();
    assert_eq!(outline(&f.library), ["A/", "  2", "  3", "B/", "1"]);
}

#[test]
fn a_folder_cant_move_into_itself_or_below_itself() {
    let f = fixture(0);
    let a = f.folder(None, "A");
    let b = f.folder(Some(a), "B");
    assert!(matches!(
        move_folder(&f.library, a, Some(a), 0),
        Err(PlaylistError::IntoItself)
    ));
    assert!(matches!(
        move_folder(&f.library, a, Some(b), 0),
        Err(PlaylistError::IntoItself)
    ));
    assert_eq!(outline(&f.library), ["A/", "  B/"]);
}

#[test]
fn imported_playlists_can_be_moved_out_of_imported() {
    let f = fixture(1);
    let imported = f.folder(None, "Imported");
    let id = f.playlist(Some(imported), "From disk", &[1]);
    f.library
        .conn()
        .execute(
            "UPDATE playlist SET source = 'imported:From disk.m3u' WHERE id = ?1",
            [id.0.as_bytes()],
        )
        .unwrap();
    move_playlist(&f.library, id, None, 0).unwrap();
    assert_eq!(outline(&f.library), ["Imported/", "From disk"]);
    assert!(matches!(
        &tree(&f.library).unwrap()[1],
        Node::Playlist { imported: true, .. }
    ));
}

// ---- Adding and ordering ----

#[test]
fn adding_a_song_already_there_asks_first() {
    let f = fixture(3);
    let id = f.playlist(None, "Mix", &[1]);

    let asked = add_songs(&f.library, id, &f.songs(&[2, 1]), Duplicates::Ask).unwrap();
    assert_eq!(
        asked,
        AddOutcome::AlreadyThere {
            songs: f.songs(&[1])
        }
    );
    assert_eq!(f.numbers(id), [1], "nothing added before the answer");

    let skipped = add_songs(&f.library, id, &f.songs(&[2, 1]), Duplicates::Skip).unwrap();
    assert_eq!(skipped, AddOutcome::Added { added: 1 });
    assert_eq!(f.numbers(id), [1, 2]);

    let anyway = add_songs(&f.library, id, &f.songs(&[1]), Duplicates::AddAnyway).unwrap();
    assert_eq!(anyway, AddOutcome::Added { added: 1 });
    assert_eq!(f.numbers(id), [1, 2, 1], "duplicates are allowed");

    let fresh = add_songs(&f.library, id, &f.songs(&[3]), Duplicates::Ask).unwrap();
    assert_eq!(fresh, AddOutcome::Added { added: 1 });
    assert_eq!(f.numbers(id), [1, 2, 1, 3]);
}

#[test]
fn unknown_songs_are_not_added() {
    let f = fixture(1);
    let id = f.playlist(None, "Mix", &[]);
    let added = add_songs(
        &f.library,
        id,
        &[SongId(Uuid::now_v7()), f.s[1]],
        Duplicates::Ask,
    )
    .unwrap();
    assert_eq!(added, AddOutcome::Added { added: 1 });
}

#[test]
fn save_queue_as_playlist_keeps_the_given_order() {
    let f = fixture(3);
    let id = f.playlist(None, "Queue", &[3, 1, 3, 2]);
    assert_eq!(f.numbers(id), [3, 1, 3, 2]);
}

#[test]
fn hand_order_changes_by_moving_entries() {
    let f = fixture(5);
    let id = f.playlist(None, "Mix", &[1, 2, 3, 4, 5]);

    move_entries(&f.library, id, &[3], 0).unwrap();
    assert_eq!(f.numbers(id), [4, 1, 2, 3, 5]);

    // Two at once, keeping their order, dropped before the 5.
    move_entries(&f.library, id, &[0, 2], 4).unwrap();
    assert_eq!(f.numbers(id), [1, 3, 4, 2, 5]);

    move_entries(&f.library, id, &[0], 99).unwrap();
    assert_eq!(f.numbers(id), [3, 4, 2, 5, 1]);
}

#[test]
fn removing_entries_by_position_keeps_other_duplicates() {
    let f = fixture(2);
    let id = f.playlist(None, "Mix", &[1, 2, 1]);
    remove_entries(&f.library, id, &[2]).unwrap();
    assert_eq!(f.numbers(id), [1, 2]);
}

#[test]
fn sorting_changes_the_view_only() {
    let f = fixture(3);
    let id = f.playlist(None, "Mix", &[2, 3, 1]);
    let by_album = Sort {
        column: SortColumn::Album,
        descending: false,
    };

    // Albums run backwards: Song 3 is "Album 7".
    assert_eq!(f.shown(id, Some(by_album)), [3, 2, 1]);
    let desc = Sort {
        column: SortColumn::Title,
        descending: true,
    };
    assert_eq!(f.shown(id, Some(desc)), [3, 2, 1]);
    assert_eq!(f.numbers(id), [2, 3, 1], "the hand order is unchanged");
    // Positions still point into the hand order.
    let view = playlist(&f.library, id, Some(by_album)).unwrap();
    assert_eq!(
        view.entries.iter().map(|e| e.position).collect::<Vec<_>>(),
        [1, 0, 2]
    );
}

#[test]
fn sorting_puts_missing_values_last_and_keeps_ties_in_hand_order() {
    let f = fixture(3);
    f.library
        .conn()
        .execute(
            "UPDATE song SET album = NULL WHERE id = ?1",
            [f.s[3].0.as_bytes()],
        )
        .unwrap();
    f.library
        .conn()
        .execute("UPDATE song SET album = 'Same'", [])
        .unwrap();
    f.library
        .conn()
        .execute(
            "UPDATE song SET album = NULL WHERE id = ?1",
            [f.s[1].0.as_bytes()],
        )
        .unwrap();
    let id = f.playlist(None, "Mix", &[1, 3, 2]);
    for descending in [false, true] {
        let sort = Sort {
            column: SortColumn::Album,
            descending,
        };
        assert_eq!(f.shown(id, Some(sort)), [3, 2, 1]);
    }
}

#[test]
fn apply_this_order_saves_the_hand_order_and_restore_brings_it_back() {
    let f = fixture(4);
    let id = f.playlist(None, "Mix", &[2, 3, 1]);
    assert!(!playlist(&f.library, id, None).unwrap().can_restore);

    let by_title = Sort {
        column: SortColumn::Title,
        descending: false,
    };
    apply_order(&f.library, id, by_title).unwrap();
    assert_eq!(f.numbers(id), [1, 2, 3]);
    assert!(playlist(&f.library, id, None).unwrap().can_restore);

    // Changes since: Song 4 added, Song 2 removed.
    add_songs(&f.library, id, &f.songs(&[4]), Duplicates::Ask).unwrap();
    remove_entries(&f.library, id, &[1]).unwrap();
    assert_eq!(f.numbers(id), [1, 3, 4]);

    restore_order(&f.library, id).unwrap();
    assert_eq!(
        f.numbers(id),
        [3, 1, 4],
        "added appended, removed stays removed"
    );
    assert!(!playlist(&f.library, id, None).unwrap().can_restore);
}

#[test]
fn only_the_most_recent_hand_order_is_kept() {
    let f = fixture(3);
    let id = f.playlist(None, "Mix", &[3, 1, 2]);
    let sort = |column, descending| Sort { column, descending };
    apply_order(&f.library, id, sort(SortColumn::Title, false)).unwrap();
    apply_order(&f.library, id, sort(SortColumn::Title, true)).unwrap();
    restore_order(&f.library, id).unwrap();
    assert_eq!(
        f.numbers(id),
        [1, 2, 3],
        "the order before the latest Apply"
    );
    let stored: Option<String> = f
        .library
        .conn()
        .query_row("SELECT previous_order FROM playlist", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, None);
}

#[test]
fn previous_order_is_a_json_list_of_song_ids() {
    let f = fixture(2);
    let id = f.playlist(None, "Mix", &[2, 1]);
    apply_order(
        &f.library,
        id,
        Sort {
            column: SortColumn::File,
            descending: false,
        },
    )
    .unwrap();
    let stored: String = f
        .library
        .conn()
        .query_row("SELECT previous_order FROM playlist", [], |r| r.get(0))
        .unwrap();
    let ids: Vec<String> = serde_json::from_str(&stored).unwrap();
    assert_eq!(
        ids,
        [f.s[2].0.simple().to_string(), f.s[1].0.simple().to_string()]
    );
}

#[test]
fn restoring_handles_duplicates() {
    let (a, b, c) = (Uuid::now_v7(), Uuid::now_v7(), Uuid::now_v7());
    assert_eq!(
        entries::restored(&[a, b, a], &[a, a, b, a, c]),
        [a, b, a, a, c],
        "an extra copy of a was added since"
    );
    assert_eq!(entries::restored(&[a, b, a], &[b, a]), [a, b]);
}

#[test]
fn missing_songs_keep_their_position_and_status() {
    let f = fixture(3);
    let id = f.playlist(None, "Mix", &[1, 2, 3]);
    f.library
        .conn()
        .execute(
            "UPDATE song SET status = 'missing' WHERE id = ?1",
            [f.s[2].0.as_bytes()],
        )
        .unwrap();
    let view = playlist(&f.library, id, None).unwrap();
    assert_eq!(view.entries[1].song.status, "missing");
    assert_eq!(f.numbers(id), [1, 2, 3]);
    // Queued in place; the Queue skips Missing Songs when it gets to them.
    let queued: Vec<_> = queue_songs(&f.library, id, None)
        .unwrap()
        .into_iter()
        .map(|q| q.song)
        .collect();
    assert_eq!(queued, f.songs(&[1, 2, 3]));
}

#[test]
fn playing_a_playlist_follows_the_order_shown() {
    let f = fixture(3);
    let id = f.playlist(None, "Mix", &[2, 3, 1]);
    let sort = Sort {
        column: SortColumn::Title,
        descending: false,
    };
    let queued: Vec<_> = queue_songs(&f.library, id, Some(sort))
        .unwrap()
        .into_iter()
        .map(|q| (q.song, q.artist))
        .collect();
    assert_eq!(queued[0], (f.s[1], Some("Artist 1".to_owned())));
    assert_eq!(queued.len(), 3);
}

// ---- Playing a folder ----

#[test]
fn playing_a_folder_queues_every_playlist_inside_once_per_song() {
    let f = fixture(6);
    let top = f.folder(None, "Top");
    let sub = f.folder(Some(top), "Sub");
    f.playlist(Some(top), "Last", &[5, 1]);
    f.playlist(Some(sub), "First", &[1, 2, 1]);
    f.playlist(Some(sub), "Second", &[3, 2, 4]);
    f.playlist(None, "Outside", &[6]);

    let queued: Vec<_> = folder_queue_songs(&f.library, top)
        .unwrap()
        .into_iter()
        .map(|q| q.song)
        .collect();
    assert_eq!(queued, f.songs(&[1, 2, 3, 4, 5]));
}

// ---- Deleting ----

#[test]
fn deleting_a_playlist_can_be_undone() {
    let f = fixture(2);
    let folder = f.folder(None, "F");
    f.playlist(Some(folder), "A", &[]);
    let b = f.playlist(Some(folder), "B", &[2, 1, 2]);
    f.playlist(Some(folder), "C", &[]);
    apply_order(
        &f.library,
        b,
        Sort {
            column: SortColumn::Title,
            descending: false,
        },
    )
    .unwrap();

    let deleted = delete_playlist(&f.library, b).unwrap();
    assert_eq!(outline(&f.library), ["F/", "  A", "  C"]);
    let entries: i64 = f
        .library
        .conn()
        .query_row("SELECT count(*) FROM playlist_entry", [], |r| r.get(0))
        .unwrap();
    assert_eq!(entries, 0);

    undo_delete(&f.library, &deleted).unwrap();
    assert_eq!(outline(&f.library), ["F/", "  A", "  B", "  C"]);
    assert_eq!(f.numbers(b), [1, 2, 2]);
    assert!(playlist(&f.library, b, None).unwrap().can_restore);
}

#[test]
fn deleting_a_folder_moves_its_contents_out_by_default() {
    let f = fixture(1);
    let outer = f.folder(None, "Outer");
    f.folder(Some(outer), "Before");
    let doomed = f.folder(Some(outer), "Doomed");
    f.folder(Some(doomed), "Inner");
    f.playlist(Some(doomed), "Kept", &[1]);
    f.playlist(Some(outer), "Already here", &[]);

    let deleted = delete_folder(&f.library, doomed, FolderDeletion::MoveContentsOut).unwrap();
    assert_eq!(
        outline(&f.library),
        [
            "Outer/",
            "  Before/",
            "  Inner/",
            "  Already here",
            "  Kept"
        ]
    );

    undo_delete(&f.library, &deleted).unwrap();
    assert_eq!(
        outline(&f.library),
        [
            "Outer/",
            "  Before/",
            "  Doomed/",
            "    Inner/",
            "    Kept",
            "  Already here"
        ]
    );
}

#[test]
fn deleting_everything_takes_the_whole_subtree_and_undo_brings_it_back() {
    let f = fixture(3);
    let a = f.folder(None, "A");
    let b = f.folder(Some(a), "B");
    let c = f.folder(Some(b), "C");
    let deep = f.playlist(Some(c), "Deep", &[3, 2]);
    f.playlist(Some(a), "Shallow", &[1]);
    f.playlist(None, "Other", &[1]);

    let deleted = delete_folder(&f.library, a, FolderDeletion::DeleteEverything).unwrap();
    assert_eq!(outline(&f.library), ["Other"]);
    let folders: i64 = f
        .library
        .conn()
        .query_row("SELECT count(*) FROM playlist_folder", [], |r| r.get(0))
        .unwrap();
    assert_eq!(folders, 0);

    // The Undo survives a trip through the UI as JSON.
    let deleted: Deleted = serde_json::from_str(&serde_json::to_string(&deleted).unwrap()).unwrap();
    undo_delete(&f.library, &deleted).unwrap();
    assert_eq!(
        outline(&f.library),
        ["A/", "  B/", "    C/", "      Deep", "  Shallow", "Other"]
    );
    assert_eq!(f.numbers(deep), [3, 2]);
}

#[test]
fn undo_leaves_out_songs_removed_since_and_relinks_imports() {
    let f = fixture(2);
    let id = f.playlist(None, "Imported one", &[1, 2]);
    f.library
        .conn()
        .execute(
            "INSERT INTO playlist_import (root_folder_id, rel_path, playlist_id, size, mtime,
                                          content_hash, imported_at)
             VALUES (1, 'x.m3u', ?1, 0, 0, x'00', 0)",
            [id.0.as_bytes()],
        )
        .unwrap();
    let deleted = delete_playlist(&f.library, id).unwrap();
    let link = |library: &Library| -> Option<Vec<u8>> {
        library
            .conn()
            .query_row("SELECT playlist_id FROM playlist_import", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(link(&f.library), None, "the file stays imported");
    f.library
        .conn()
        .execute("DELETE FROM song WHERE id = ?1", [f.s[1].0.as_bytes()])
        .unwrap();

    undo_delete(&f.library, &deleted).unwrap();
    assert_eq!(f.numbers(id), [2]);
    assert_eq!(link(&f.library), Some(id.0.as_bytes().to_vec()));
}

#[test]
fn undo_puts_things_at_the_top_level_if_their_folder_is_gone() {
    let f = fixture(0);
    let a = f.folder(None, "A");
    let p = f.playlist(Some(a), "P", &[]);
    let deleted = delete_playlist(&f.library, p).unwrap();
    delete_folder(&f.library, a, FolderDeletion::DeleteEverything).unwrap();
    undo_delete(&f.library, &deleted).unwrap();
    assert_eq!(outline(&f.library), ["P"]);
}

// ---- Read-only ----

#[test]
fn a_read_only_library_refuses_every_change() {
    let f = fixture(1);
    let mut library = f.library;
    let id = create_playlist(&library, None, "Mix", &[f.s[1]]).unwrap();
    let folder = create_folder(&library, None, "F").unwrap();
    library.publish().unwrap();
    let other = AppData::at(f.dir.path().join("other")).with_device_name("Other");
    let Opened::LeaseHeld(held) =
        Library::open_folder(&other, &f.dir.path().join("Music")).unwrap()
    else {
        panic!("the first device holds the lease");
    };
    let ro = held.open_read_only().unwrap();
    let read_only = |r: Result<(), PlaylistError>| {
        assert!(
            matches!(r, Err(PlaylistError::Library(LibraryError::ReadOnly))),
            "{r:?}"
        )
    };

    read_only(create_playlist(&ro, None, "New", &[]).map(drop));
    read_only(create_folder(&ro, None, "New").map(drop));
    read_only(rename_playlist(&ro, id, "X"));
    read_only(rename_folder(&ro, folder, "X"));
    read_only(move_playlist(&ro, id, Some(folder), 0));
    read_only(move_folder(&ro, folder, None, 1));
    read_only(add_songs(&ro, id, &[f.s[1]], Duplicates::AddAnyway).map(drop));
    read_only(remove_entries(&ro, id, &[0]));
    read_only(move_entries(&ro, id, &[0], 1));
    let sort = Sort {
        column: SortColumn::Title,
        descending: false,
    };
    read_only(apply_order(&ro, id, sort));
    read_only(restore_order(&ro, id));
    read_only(delete_playlist(&ro, id).map(drop));
    read_only(delete_folder(&ro, folder, FolderDeletion::DeleteEverything).map(drop));
    let deleted = delete_playlist(&library, id).unwrap();
    read_only(undo_delete(&ro, &deleted));

    // Reading and exporting still work.
    assert_eq!(outline(&ro), ["F/", "Mix"]);
    let file = f.dir.path().join("mix.m3u8");
    export_playlist(&ro, id, &file).unwrap();
    assert!(std::fs::read_to_string(file).unwrap().contains("1.mp3"));
}

#[test]
fn an_undo_from_another_library_is_refused() {
    let one = fixture(0);
    let two = fixture(0);
    let id = one.playlist(None, "P", &[]);
    let deleted = delete_playlist(&one.library, id).unwrap();
    assert!(matches!(
        undo_delete(&two.library, &deleted),
        Err(PlaylistError::OtherLibrary)
    ));
}

// ---- Export ----

#[test]
fn a_playlist_exports_as_utf8_m3u8_relative_to_where_it_is_saved() {
    let f = fixture(2);
    f.library
        .conn()
        .execute_batch(
            "UPDATE song SET rel_path = 'Björk/Jóga.flac', title = 'Jóga', duration_ms = 305600
                 WHERE rel_path = '1.mp3';
             UPDATE song SET title = NULL, duration_ms = NULL WHERE rel_path = '2.mp3';
             DELETE FROM tag WHERE value = 'Artist 2';",
        )
        .unwrap();
    let id = f.playlist(None, "Mix", &[1, 2]);
    let lists = f.music().join("Lists");
    std::fs::create_dir(&lists).unwrap();
    let file = lists.join("Mix.m3u8");

    export_playlist(&f.library, id, &file).unwrap();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        "#EXTM3U\n\
         # Exported by OpenTransorma\n\
         #EXTINF:306,Artist 1 - Jóga\n../Björk/Jóga.flac\n\
         #EXTINF:-1,2\n../2.mp3\n"
    );
}

#[test]
fn exported_paths_climb_out_of_unrelated_folders() {
    let root = PathBuf::from("/m/Music");
    assert_eq!(
        relative_path(&PathBuf::from("/m/Music"), &root.join("A").join("x.mp3")),
        "A/x.mp3"
    );
    assert_eq!(
        relative_path(&PathBuf::from("/home/me/Desktop"), &root.join("x.mp3")),
        "../../../m/Music/x.mp3"
    );
}

#[test]
fn a_folder_exports_one_file_per_playlist_mirroring_its_tree() {
    let f = fixture(3);
    let top = f.folder(None, "Road: trips");
    let sub = f.folder(Some(top), "Summer");
    f.playlist(Some(top), "Mix", &[1]);
    f.playlist(Some(top), "mix", &[2]);
    f.playlist(Some(sub), "Beach/Sun", &[3]);
    let dest = f.dir.path().join("out");
    std::fs::create_dir(&dest).unwrap();
    std::fs::create_dir(dest.join("Road_ trips")).unwrap();

    let written = export_folder_files(&f.library, top, &dest).unwrap();
    assert_eq!(written.file_name().unwrap(), "Road_ trips (2)");
    let mix = std::fs::read_to_string(written.join("Mix.m3u8")).unwrap();
    assert!(mix.ends_with("\n../../Music/1.mp3\n"), "{mix}");
    assert!(written.join("mix (2).m3u8").exists());
    let beach = std::fs::read_to_string(written.join("Summer").join("Beach_Sun.m3u8")).unwrap();
    assert!(beach.ends_with("\n../../../Music/3.mp3\n"), "{beach}");
}

#[test]
fn a_folder_exports_as_one_combined_playlist_without_duplicates_by_default() {
    let f = fixture(3);
    let top = f.folder(None, "Top");
    let sub = f.folder(Some(top), "Sub");
    f.playlist(Some(top), "B", &[3, 1]);
    f.playlist(Some(sub), "A", &[1, 2]);
    let file = f.music().join("all.m3u8");

    export_folder_combined(&f.library, top, &file, false).unwrap();
    let paths = |text: String| -> Vec<String> {
        text.lines()
            .filter(|l| !l.starts_with('#'))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        paths(std::fs::read_to_string(&file).unwrap()),
        ["1.mp3", "2.mp3", "3.mp3"]
    );
    export_folder_combined(&f.library, top, &file, true).unwrap();
    assert_eq!(
        paths(std::fs::read_to_string(&file).unwrap()),
        ["1.mp3", "2.mp3", "3.mp3", "1.mp3"]
    );
}
