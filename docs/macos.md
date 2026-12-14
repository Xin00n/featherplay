# featherplay on macOS (experimental)

The macOS build is new and has no release files yet: you build it from source. It's the same
app as on Windows and Linux, built from the same code. These parts are macOS's own:

- **Media keys and Now Playing.** The play/pause, next and previous keys, AirPods, and the
  Now Playing widget in Control Center and on the lock screen all control featherplay. The
  widget shows the song, its cover, and a scrubber you can drag.
- **The menu bar icon.** A click drops the mini player under it (the cover, the song, the
  progress and the controls), as Apple Music's player hangs from its icon; a right click (or
  Control-click) opens the menu, with the same entries as the Windows tray menu: the song,
  Play or Pause, Previous, Next, Like, Not for me, the sleep timer, Show featherplay and Quit.
- **The session** is kept in your login keychain. macOS lets the same program read it back,
  and a development build is a new program to it after each rebuild, so macOS may ask for
  your login password to let it read its own sign-in again.
- **Signing in.** featherplay opens Chrome, Edge, Brave, Vivaldi, Firefox, Opera or Yandex
  Browser on a temporary profile, and you sign in there. Closing a window doesn't quit a
  browser on a Mac, so featherplay watches the profile instead. Once YouTube's session
  cookie is in it (a few seconds after you reach YouTube Music), featherplay quits the
  browser itself and reads the cookies that profile kept. You can also quit it yourself
  (⌘Q). A Chromium browser encrypts its cookies with a key in your login keychain (its
  "Chrome Safe Storage" item, or "Brave Safe Storage", and so on) that only the browser
  reads: featherplay starts it once more on the temporary profile, without a window, and
  the browser hands over that profile's cookies itself. featherplay never asks for that key,
  and never opens your own browser profile. If macOS asks whether featherplay may use a
  "Safe Storage" item, choose **Deny** and tell us. Firefox doesn't encrypt them. Safari
  isn't offered, because no other app may read its cookies. You can also sign in by pasting a request copied from the developer tools
  (⌥⌘I): Sign in > Paste from any browser. The browser starts as responsible for itself, so
  its own prompts (a passkey, the camera) name the browser, not featherplay. That uses a
  private macOS function; on a macOS without it, the browser still starts, and those prompts
  name featherplay.
- **Notifications** are posted through Notification Center by `osascript`. Until
  featherplay is a signed app that posts its own, macOS lists them under Script Editor.
- **Start when you log in** (Settings > Window) writes a launch agent,
  `~/Library/LaunchAgents/dev.candygoogy.featherplay.plist`.
- **Global hotkeys** work once you allow featherplay under System Settings > Privacy &
  Security > Accessibility. macOS asks the first time a hotkey is set.

## Building

You need the Xcode command line tools (`xcode-select --install`) and Rust from
[rustup](https://rustup.rs). `rust-toolchain.toml` pins the Rust version, so the first build
installs it. Then:

```sh
cargo build -p featherplay
FEATHERPLAY_HOME=/tmp/featherplay-dev ./target/debug/featherplay
```

`FEATHERPLAY_HOME` keeps a development copy's settings and cache apart from an installed
copy's. Without it, settings go in `~/Library/Application Support/featherplay`, the cache in
`~/Library/Caches/featherplay` and the log in `~/Library/Logs/featherplay`.

There's no app bundle or release yet: that's to come, with its icon, in a later change.
Run from a terminal, macOS treats the binary as part of the terminal for its prompts.

## Known limits

- **No update in place.** featherplay tells you when there's a newer version and links to
  its page, but doesn't install it.
- **No desktop lyrics.**
- **The shortcut hints say Ctrl** (Ctrl+K, Ctrl+B and so on). On a Mac you press ⌘ instead:
  ⌘K focuses the search, ⌘B folds the sidebar.
- **Helpers outlive a crash.** If featherplay crashes or is force-quit while yt-dlp or Deno
  is running, the helper keeps going until its work ends (on Linux the kernel ends it).
  When featherplay quits normally, it ends them.
- **The body text is Segoe UI Variable's fallback** (macOS has no Segoe), so the pixel checks
  in the app's tests that measure text run as on Linux, with `FEATHERPLAY_PIXELS=unchecked`.

Reports help, good or bad ([open an issue](https://github.com/candygoogy/featherplay/issues)).
