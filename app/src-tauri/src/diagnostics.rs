//! The log file (#168): every build, installed ones included, writes a log to the OS's
//! log folder, so a tester has something to send when something goes wrong. Settings
//! shows the folder and **Show log file** reveals it.
//!
//! What it holds: Info and above from the app's own crates, Warn and above from the
//! libraries it uses (Error for the tag and audio readers, which warn about harmless
//! oddities in nearly every file), and panics. Lines at Info and above name no Song,
//! Tag value or full path into the Library: those stay at Debug.
//!
//! | OS      | Folder                                                    |
//! | ------- | --------------------------------------------------------- |
//! | macOS   | `~/Library/Logs/io.github.dorianclay.opentransorma`       |
//! | Windows | `%LOCALAPPDATA%\io.github.dorianclay.opentransorma\logs`  |
//! | Linux   | `~/.local/share/io.github.dorianclay.opentransorma/logs`  |

use std::path::{Path, PathBuf};

use log::LevelFilter;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_log::{RotationStrategy, Target, TargetKind, TimezoneStrategy};

/// The log file's name, without `.log`; older files are `opentransorma_<date>.log`.
const LOG_FILE_NAME: &str = "opentransorma";

/// What gets logged, and where. Built by [`log_config`]; a plain value so it can be
/// tested without a running app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogConfig {
    /// For every target not in `per_target`: the libraries the app uses.
    pub default_level: LevelFilter,
    /// Levels for these targets and the modules under them.
    pub per_target: Vec<(&'static str, LevelFilter)>,
    /// Only errors from targets starting with these, every crate of a family included
    /// (`symphonia` covers `symphonia_core`, `symphonia_format_riff`, …).
    pub errors_only: Vec<&'static str>,
    /// Also print to the terminal (development builds).
    pub stdout: bool,
    /// A file grows to this many bytes before a new one is started.
    pub max_file_size: u128,
    /// Older files kept besides the current one.
    pub older_files_kept: usize,
}

/// The log configuration: the same levels in every build, plus the terminal in
/// development builds.
pub fn log_config(debug_build: bool) -> LogConfig {
    LogConfig {
        default_level: LevelFilter::Warn,
        per_target: vec![
            // The app's own crates.
            ("opentransorma_core", LevelFilter::Info),
            ("opentransorma_app_lib", LevelFilter::Info),
        ],
        // The audio and tag readers warn about harmless quirks in nearly every file
        // ("skipped N bytes of junk", "ignoring unknown chunk", "Skipping empty data
        // atom"): a large Library would fill the log with them.
        errors_only: vec!["symphonia", "lofty"],
        stdout: debug_build,
        max_file_size: 2_000_000,
        older_files_kept: 4,
    }
}

/// The log plugin for [`log_config`]: the log folder, plus the terminal when asked.
pub fn log_plugin<R: Runtime>(config: LogConfig) -> TauriPlugin<R> {
    let mut targets = vec![Target::new(TargetKind::LogDir {
        file_name: Some(LOG_FILE_NAME.into()),
    })];
    if config.stdout {
        targets.push(Target::new(TargetKind::Stdout));
    }
    let mut builder = tauri_plugin_log::Builder::new()
        .clear_targets()
        .targets(targets)
        .level(config.default_level)
        .max_file_size(config.max_file_size)
        .rotation_strategy(RotationStrategy::KeepSome(config.older_files_kept))
        .timezone_strategy(TimezoneStrategy::UseLocal);
    for &(target, level) in &config.per_target {
        builder = builder.level_for(target, level);
    }
    builder
        .filter(move |meta| config.passes_errors_only(meta.target(), meta.level()))
        .build()
}

impl LogConfig {
    /// Whether a record gets past [`LogConfig::errors_only`].
    fn passes_errors_only(&self, target: &str, level: log::Level) -> bool {
        level <= log::Level::Error || !self.errors_only.iter().any(|p| target.starts_with(p))
    }
}

/// Logs a panic (its message and where it happened) before the default hook prints it
/// and the thread unwinds or the app exits.
pub fn install_panic_hook() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("(no message)");
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed");
        match info.location() {
            Some(at) => log::error!(
                "panic on thread {thread} at {}:{}: {message}",
                at.file(),
                at.line()
            ),
            None => log::error!("panic on thread {thread}: {message}"),
        }
        log::logger().flush();
        default_hook(info);
    }));
}

fn log_dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    app.path().app_log_dir().map_err(|e| e.to_string())
}

/// The folder the log files are in, for Settings.
#[tauri::command]
pub fn log_folder(app: AppHandle) -> Result<PathBuf, String> {
    log_dir(&app)
}

/// **Show log file**: the log file selected in Finder or Explorer, or its folder
/// opened in the file manager (Linux, or before there is a file).
#[tauri::command]
pub fn reveal_log_folder(app: AppHandle) -> Result<(), String> {
    let dir = log_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(LOG_FILE_NAME).with_extension("log");
    reveal(&dir, file.is_file().then_some(file.as_path()))
        .map_err(|e| format!("couldn't open the log folder: {e}"))
}

#[cfg(target_os = "macos")]
fn reveal(dir: &Path, file: Option<&Path>) -> std::io::Result<()> {
    let mut open = std::process::Command::new("open");
    match file {
        Some(file) => open.arg("-R").arg(file),
        None => open.arg(dir),
    };
    open.spawn().map(drop)
}

#[cfg(target_os = "windows")]
fn reveal(dir: &Path, file: Option<&Path>) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let mut explorer = std::process::Command::new("explorer");
    match file {
        // Explorer parses its own command line: `/select,"path"` as one argument.
        Some(file) => explorer.raw_arg(format!("/select,\"{}\"", file.display())),
        None => explorer.arg(dir),
    };
    // Explorer's exit code means nothing, so it isn't waited for.
    explorer.spawn().map(drop)
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn reveal(dir: &Path, _file: Option<&Path>) -> std::io::Result<()> {
    std::process::Command::new("xdg-open")
        .arg(dir)
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The most detailed level a target gets into the log at: the longest matching
    /// `per_target` prefix at a `::` boundary, as fern picks it, then the filter.
    fn level_of(config: &LogConfig, target: &str) -> LevelFilter {
        let level = config
            .per_target
            .iter()
            .filter(|(prefix, _)| {
                target == *prefix
                    || target
                        .strip_prefix(prefix)
                        .is_some_and(|rest| rest.starts_with("::"))
            })
            .max_by_key(|(prefix, _)| prefix.len())
            .map_or(config.default_level, |(_, level)| *level);
        [
            log::Level::Trace,
            log::Level::Debug,
            log::Level::Info,
            log::Level::Warn,
            log::Level::Error,
        ]
        .into_iter()
        .find(|l| *l <= level && config.passes_errors_only(target, *l))
        .map_or(LevelFilter::Off, |l| l.to_level_filter())
    }

    #[test]
    fn the_app_logs_info_and_libraries_only_warnings() {
        let config = log_config(false);
        assert_eq!(
            level_of(&config, "opentransorma_core::scan::read_tags"),
            LevelFilter::Info
        );
        assert_eq!(
            level_of(&config, "opentransorma_app_lib::session"),
            LevelFilter::Info
        );
        for library in ["tao::platform_impl", "wry", "zbus::connection", "reqwest"] {
            assert_eq!(level_of(&config, library), LevelFilter::Warn, "{library}");
        }
        // A crate whose name only starts like the app's isn't the app.
        assert_eq!(
            level_of(&config, "opentransorma_coreish"),
            LevelFilter::Warn
        );
    }

    #[test]
    fn the_tag_and_audio_readers_log_only_errors() {
        let config = log_config(false);
        for chatty in [
            "lofty::mp4::ilst::read",
            "symphonia_core::formats::probe",
            "symphonia_format_riff::common",
            "symphonia_bundle_mp3",
            "symphonia_codec_adpcm::new_crate",
        ] {
            assert_eq!(level_of(&config, chatty), LevelFilter::Error, "{chatty}");
        }
    }

    #[test]
    fn installed_builds_log_only_to_the_file_size_limited_and_rotated() {
        let release = log_config(false);
        assert!(!release.stdout);
        assert_eq!(release.max_file_size, 2_000_000);
        assert_eq!(release.older_files_kept, 4);
        let debug = log_config(true);
        assert!(debug.stdout);
        assert_eq!(
            LogConfig {
                stdout: false,
                ..debug
            },
            release
        );
    }
}
