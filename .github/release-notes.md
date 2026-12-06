## Install

Download the file for your system from **Assets** below. `SHA256SUMS.txt` lists every file's SHA-256 checksum.

- **macOS 12 or later** (Apple Silicon and Intel): the `.dmg`. The app isn't notarized by Apple, so the first launch needs one extra step: open the app once, then go to **System Settings → Privacy & Security** and click **Open Anyway**. Or, in Terminal: `xattr -dr com.apple.quarantine /Applications/OpenTransorma.app`. After an update, macOS may ask again for access to your music folders.
- **Windows 10 (1809) or later**: the `-setup.exe` installer (or the `.msi`). The installer isn't code-signed yet, so Windows may say "Windows protected your PC": click **More info → Run anyway**.
- **Linux** (x86_64; Ubuntu 22.04, Fedora 38 or newer): the `.AppImage` (`chmod +x`, then run it; it updates itself), or the `.deb` / `.rpm`, which don't update themselves: install the newer package from a later release with your package manager.

Installed apps offer each new release with **Update available · Restart to update**. They never update while a Song is playing.

Something not working? [Open an issue](https://github.com/dorianclay/OpenTransorma/issues/new) and attach the log file: **Settings → Diagnostics → Show log file**.

