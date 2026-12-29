//! Showing a file in the OS's file manager: Finder, Explorer, or the file manager's
//! folder on Linux; and opening one of Last.fm's pages in the browser. Paths and
//! addresses are passed as arguments to the program itself, never through a shell.

use std::path::Path;
use std::process::Command;

use opentransorma_core::lastfm::connect::Page;
use opentransorma_core::queue::SongId;

use crate::song_files::SongLookup;
use crate::{Shared, blocking};

/// **Show in Finder** (Explorer, the file manager): a Song's file, selected in its
/// folder. Only asks whether the file is there, so a Cloud-only file isn't downloaded.
#[tauri::command]
pub async fn reveal_song(id: SongId, state: Shared<'_>) -> Result<(), String> {
    let library = state.library.clone();
    blocking(move || reveal_song_with(&library, id, reveal)).await
}

fn reveal_song_with(
    library: &dyn SongLookup,
    id: SongId,
    show: impl FnOnce(&Path, Option<&Path>) -> std::io::Result<()>,
) -> Result<(), String> {
    let (path, _) = library.locate(id).ok_or("it's no longer in the library")?;
    if !path.try_exists().map_err(|e| e.to_string())? {
        return Err("its file can no longer be found".into());
    }
    let folder = path.parent().ok_or("it has no folder")?;
    show(folder, Some(&path)).map_err(|e| e.to_string())
}

/// Shows `file` selected in the file manager, or opens `dir` when there is none.
pub fn reveal(dir: &Path, file: Option<&Path>) -> std::io::Result<()> {
    // Not waited for: Explorer's exit code means nothing, and some file managers stay.
    command(dir, file).spawn().map(drop)
}

#[cfg(target_os = "macos")]
fn command(dir: &Path, file: Option<&Path>) -> Command {
    let mut open = Command::new("open");
    match file {
        Some(file) => open.arg("-R").arg(file),
        None => open.arg(dir),
    };
    open
}

#[cfg(target_os = "windows")]
fn command(dir: &Path, file: Option<&Path>) -> Command {
    use opentransorma_core::library::songs::without_verbatim;
    use std::os::windows::process::CommandExt;
    let mut explorer = Command::new("explorer");
    match file {
        Some(file) => explorer.raw_arg(explorer_select(file)),
        None => explorer.arg(without_verbatim(dir)),
    };
    explorer
}

/// Explorer parses its own command line: `/select,"path"` as one argument. A Windows
/// file name can't hold a quote, and Explorer doesn't take the `\\?\` form of a path
/// that a Library's Root Folder is kept in.
#[cfg(any(target_os = "windows", test))]
fn explorer_select(file: &Path) -> String {
    let file = opentransorma_core::library::songs::without_verbatim(file);
    format!("/select,\"{}\"", file.display())
}

/// There is no common way to select a file, so its folder is opened.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn command(dir: &Path, _file: Option<&Path>) -> Command {
    let mut open = Command::new("xdg-open");
    open.arg(dir);
    open
}

/// Opens one of Last.fm's own pages in the browser. Takes a [`Page`] rather than an
/// address, so nothing else can be opened. Never log its address or this command: it can
/// hold the user's API key.
pub fn open_page(page: &Page) -> std::io::Result<()> {
    page_command(&page.address()).spawn().map(drop)
}

#[cfg(target_os = "macos")]
fn page_command(address: &str) -> Command {
    let mut open = Command::new("open");
    open.arg(address);
    open
}

/// What a double-clicked link does, without `cmd`, which would take the `&` in an address
/// for the end of a command. (Explorer opens a folder for some addresses with a `?`.)
#[cfg(target_os = "windows")]
fn page_command(address: &str) -> Command {
    let mut open = Command::new("rundll32.exe");
    open.arg("url.dll,FileProtocolHandler").arg(address);
    open
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn page_command(address: &str) -> Command {
    let mut open = Command::new("xdg-open");
    open.arg(address);
    open
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use opentransorma_core::library::songs::SongLocation;
    use opentransorma_core::playback::Loudness;
    use uuid::Uuid;

    use super::*;

    /// A Library whose every Song is at one path, or that has none.
    struct At(Option<PathBuf>);

    impl SongLookup for At {
        fn locate(&self, _song: SongId) -> Option<(PathBuf, SongLocation)> {
            let location = SongLocation {
                rel_path: String::new(),
                status: "present".into(),
                cloud_only: true,
            };
            self.0.clone().map(|path| (path, location))
        }
        fn loudness(&self, _path: &Path) -> Option<Loudness> {
            None
        }
    }

    fn try_reveal(library: At) -> (Result<(), String>, Option<PathBuf>) {
        let mut shown = None;
        let result = reveal_song_with(&library, SongId(Uuid::nil()), |_, file| {
            shown = file.map(Path::to_owned);
            Ok(())
        });
        (result, shown)
    }

    #[test]
    fn a_song_is_shown_by_its_path_and_a_file_that_is_gone_is_said_to_be() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a song.flac");
        std::fs::write(&path, b"audio").unwrap();
        assert_eq!(
            try_reveal(At(Some(path.clone()))),
            (Ok(()), Some(path.clone()))
        );

        std::fs::remove_file(&path).unwrap();
        let (result, shown) = try_reveal(At(Some(path)));
        assert_eq!(result.unwrap_err(), "its file can no longer be found");
        assert_eq!(shown, None);
        assert!(try_reveal(At(None)).0.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_path_is_one_argument_whatever_is_in_it() {
        let file = Path::new("/m/$(rm x)/a \"b\"; 'c' & d.flac");
        let dir = file.parent().unwrap();
        let command = command(dir, Some(file));
        let args: Vec<_> = command.get_args().collect();
        #[cfg(target_os = "macos")]
        assert_eq!(args, ["-R".as_ref(), file.as_os_str()]);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(args, [dir.as_os_str()]);
    }

    #[test]
    fn a_page_is_opened_by_its_whole_address_as_one_argument() {
        use opentransorma_core::lastfm::Secret;
        let page = Page::Allow {
            key: Secret::new("fake key\" & calc"),
            token: Secret::new("fake-token"),
        };
        let command = page_command(&page.address());
        let shell = ["cmd", "cmd.exe", "sh", "powershell"];
        assert!(!shell.iter().any(|s| command.get_program() == *s));
        let address = command.get_args().last().unwrap().to_str().unwrap();
        assert_eq!(
            address,
            "https://www.last.fm/api/auth/?api_key=fake%20key%22%20%26%20calc&token=fake-token"
        );
        // Windows quotes an argument only for these, and rundll32 would keep the quotes.
        assert!(!address.contains([' ', '"', '\t']));
    }

    #[test]
    fn explorer_gets_a_plain_quoted_path() {
        assert_eq!(
            explorer_select(Path::new(r"\\?\C:\Music\A, B\1 & 2.flac")),
            r#"/select,"C:\Music\A, B\1 & 2.flac""#
        );
        assert_eq!(
            explorer_select(Path::new(r"\\?\UNC\nas\music\a.flac")),
            r#"/select,"\\nas\music\a.flac""#
        );
    }
}
