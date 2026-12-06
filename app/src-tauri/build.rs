fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        dock_tile::build();
    }
    tauri_build::build()
}

/// The Dock tile plug-in (#157, `docktile/`): built into
/// `gen/docktile/OpenTransormaDockTile.docktileplugin`, a universal (arm64 + x86_64),
/// ad-hoc signed bundle that `bundle.macOS.files` in tauri.conf.json copies into the
/// app's `Contents/PlugIns/`.
mod dock_tile {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const NAME: &str = "OpenTransormaDockTile";

    /// Runs `command`; fails the build with its output if it fails. Anything it prints
    /// on stderr shows as Cargo warnings when `warn` (compiler warnings).
    fn run(what: &str, warn: bool, command: &mut Command) {
        let output = command
            .output()
            .unwrap_or_else(|e| panic!("couldn't run {what}: {e}"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success(),
            "{what} failed ({}): {}{stderr}",
            output.status,
            String::from_utf8_lossy(&output.stdout)
        );
        for line in stderr.lines().filter(|_| warn) {
            println!("cargo:warning={what}: {line}");
        }
    }

    pub fn build() {
        let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        let source = manifest.join("docktile");
        let code = source.join(format!("{NAME}.m"));
        let plist = source.join("Info.plist");
        let bundle = manifest
            .join("gen/docktile")
            .join(format!("{NAME}.docktileplugin"));
        let contents = bundle.join("Contents");
        let built_plist = contents.join("Info.plist");

        println!("cargo:rerun-if-changed={}", code.display());
        println!("cargo:rerun-if-changed={}", plist.display());
        // Rebuilt when the bundle is missing (see the end of this function).
        println!("cargo:rerun-if-changed={}", built_plist.display());

        if bundle.exists() {
            fs::remove_dir_all(&bundle).unwrap();
        }
        fs::create_dir_all(contents.join("MacOS")).unwrap();

        run(
            "clang",
            true,
            Command::new("xcrun")
                .args(["clang", "-bundle", "-fobjc-arc", "-O2", "-Wall", "-Wextra"])
                .args(["-arch", "arm64", "-arch", "x86_64"])
                .arg("-mmacosx-version-min=12.0")
                .args(["-framework", "AppKit"])
                .arg("-o")
                .arg(contents.join("MacOS").join(NAME))
                .arg(&code),
        );

        let info = fs::read_to_string(&plist)
            .unwrap()
            .replace("@VERSION@", env!("CARGO_PKG_VERSION"));
        fs::write(&built_plist, info).unwrap();
        run(
            "plutil",
            false,
            Command::new("plutil").arg("-lint").arg(&built_plist),
        );

        // Signed on its own so the app's signature (Tauri's bundler signs the app, not
        // what bundle.macOS.files adds) seals a signed nested bundle.
        run(
            "codesign",
            false,
            Command::new("codesign")
                .args(["--force", "--sign", "-", "--timestamp=none"])
                .arg(&bundle),
        );

        // Cargo reruns a build script when a watched file is newer than its last run;
        // date the built Info.plist back to its source's so only a missing bundle (or
        // a changed source) rebuilds it, not every build.
        set_modified_like(&built_plist, &plist);
    }

    fn set_modified_like(path: &Path, like: &Path) {
        let time = fs::metadata(like).unwrap().modified().unwrap();
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }
}
