# Contributing to featherplay

Bug reports, fixes and small features are welcome. For anything bigger than a fix, open an
issue first so we can agree on it before you spend the time. Questions go in
[Discussions](https://github.com/candygoogy/featherplay/discussions), and security problems
go through [SECURITY.md](SECURITY.md), not an issue.

## Scope

featherplay stays small on purpose, so some changes won't be merged, however well they're
made:

- Audio only. No video playback, video quality or captions.
- No downloads. It streams; it doesn't save songs or videos.
- No telemetry: no analytics, usage stats or crash uploads, and no server of its own.
- Windows and Linux, for now.
- The name, the icon and the window title never carry the YouTube or YouTube Music name or
  Google's logos.

## The code

A Cargo workspace. The app is `apps/featherplay`; the rest are libraries it uses.

| Crate | What it does |
|---|---|
| `crates/core` | The pure logic: the track model, the play queue, the player state machine, the scrobble rules and what a signed-in session's cookies look like. No I/O. |
| `crates/ytm` | The music catalogue and library over ytmapi-rs, signed in with the session's cookies or signed out; `convert` turns raw responses into `core` types and is tested on recorded fixtures. |
| `crates/streams` | Stream URLs for tracks: one InnerTube request of its own, else the yt-dlp sidecar. Also downloads and checks the yt-dlp and Deno sidecars. |
| `crates/audio` | The audio engine on its own thread: 1 MiB `Range` downloads into a temp file, AAC/MP4 decoding with Symphonia and Opus/WebM with opus-decoder, the sound processing (`dsp/`: equalizer, compressor, limiter; crossfade, speed and silence skipping beside it), output through rodio and cpal. |
| `crates/store` | What's kept on disk and in the OS: paths, settings, the saved session, the lyrics chosen per song, secrets (Credential Manager on Windows, the Secret Service on Linux), the Library's cache and where songs are silent. |
| `crates/proxy` | Which proxy a request goes through: a custom proxy from Settings (`http://`, `https://`, `socks4://`, `socks4a://`, `socks5://`, `socks5h://`), else the environment, else Windows' auto-detection, proxy script or manual proxy, looked up in the background (on Linux, custom proxy or the environment). Every HTTP client is built from its `client()` or `shared_api_client()`, with its TLS. Also the check whether the DNS sends YouTube's hosts away from Google (`dns`), and the DNS over HTTPS lookup behind "Look up YouTube directly" (`doh`). |
| `crates/lyrics` | The LRC format, the LRCLIB lookup and its text search, the Lyrictified and Unison lookups and the TTML and enhanced LRC parsers they share (lyrics timed by the word), and the batched Google Translate client for optional translation and romanization. No disk cache, no retries. |
| `crates/lastfm` | The Last.fm client: request signing, the desktop auth flow, scrobbling and the offline queue. |
| `crates/listenbrainz` | The ListenBrainz client: `submit-listens` (now playing, single listens, the offline queue) and `validate-token`. |
| `crates/integrations` | The services and the commands: global hotkeys (with the quick search's), SponsorBlock, Discord presence, the local API and Amuse endpoint, and `UiCommand` and `NowPlaying`, which turn the OS parts' events into commands and the playing song into what they show. |
| `crates/platform` | Everything that talks to the operating system, behind plain functions and types: the tray, media controls (SMTC, MPRIS), taskbar buttons, notifications, the credential store, the browsers for the sign-in, windows, the single-instance guard, the entry that starts featherplay at sign-in, fonts, the clipboard, threads and memory. One module per OS (`windows`, `linux`, `macos`), picked at compile time; `supports()` says which features an OS lacks. |
| `crates/controller` | Everything the app does without a window: the controller that ties the crates together, scrobbling, Discord presence, the data source the pages share (and its `--fixtures`), the log and Copy diagnostics, the update check. Its tests need no window: `cargo nextest run -p featherplay-controller`. |
| `apps/featherplay` | The app: the Slint UI (`ui/`), the pages and the window, startup, and the offscreen snapshot mode. `apps/featherplay/ui/README.md` explains how the UI is laid out. |

`vendor/` holds patched third-party crates and stays out of fmt and clippy. `site/` is the
website, and `packaging/` holds the installer script, the winget and Scoop manifests and
the Linux packaging (`packaging/linux/`). `scripts/` has the quick Linux check and the
Linux test rigs CI runs.

## Building

You need Windows 10 or 11 (or Linux, below) and Rust from [rustup](https://rustup.rs).
`rust-toolchain.toml` pins the Rust version (with clippy and rustfmt), so rustup installs
the right one on the first build, and CI builds with the same one.

```
cargo build -p featherplay
cargo build --release -p featherplay --features gpu
```

`--features gpu` (Windows only) adds the GPU renderer the published exe draws with
(Settings › Window › Performance); without it everything draws in software, as the tests and
the Linux build do.

Set `FEATHERPLAY_HOME` to a folder of your own while you work. Settings, cache and the
helpers then go there instead of `%APPDATA%` and `%LOCALAPPDATA%`, and your installed
featherplay is left alone.

`FEATHERPLAY_SIDECARS_DIR` names another folder for the helpers, yt-dlp and Deno, in every
build, release builds included: featherplay uses them from there instead of `sidecars` in
its cache folder, and downloads them there when they're missing. Testers' launchers and
packagers who provide their own helpers use it.

The build keys are optional. Official builds compile in a Last.fm API key and secret and a
Discord application ID from `LASTFM_API_KEY`, `LASTFM_API_SECRET` and `DISCORD_CLIENT_ID`.
Without them everything builds and the tests pass; Last.fm then needs your own API key
(Settings > Scrobbling > API settings), and Discord status needs your own **Custom app ID**
(Settings > Discord).

The installer needs [Inno Setup](https://jrsoftware.org/isinfo.php) 6.7 or later.
`packaging/windows/build-installer.sh` builds the release exe and then
`target/installer/featherplay-setup-<version>.exe`. It refuses to build without the keys
unless you set `ALLOW_NO_KEYS=1`; its header lists the other settings.

### Linux

The Linux build is experimental, for x86_64 and aarch64. On Debian or Ubuntu, install the
headers the native crates build against (the list CI's `linux` job in
`.github/workflows/ci.yml` installs):

```
sudo apt-get install pkg-config clang libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libwayland-dev libx11-dev libxcursor-dev libxrandr-dev \
  libxi-dev libasound2-dev libdbus-1-dev
```

Then build with the same `cargo` commands. No OpenSSL is needed: the TLS is rustls, built
into the binary. Without `FEATHERPLAY_HOME`, settings go in `~/.config/featherplay`, the
cache in `~/.cache/featherplay` and the log in `~/.local/state/featherplay/logs`.

`packaging/linux/build-linux.sh` builds the release binary and packages it for the
machine's architecture as `target/linux/featherplay-<arch>.AppImage` and
`featherplay-<arch>.tar.gz`. It downloads appimagetool and the AppImage runtime, pinned by
SHA256, and takes the keys and `ALLOW_NO_KEYS=1` as the installer script does; its header
lists the other settings. It also needs `patchelf`: the AppImage carries the keyboard and X11
libraries that the AppImage excludelist leaves to the AppImage, copied from the build
machine, and its copy of the binary finds them through its RUNPATH. Releases are built on
Ubuntu 22.04, so the binary needs glibc 2.35 or newer. A build on a newer distribution needs that one's glibc;
`MAX_GLIBC=2.35` makes the script refuse such a binary.

### macOS

The macOS build is experimental, for Apple silicon and Intel Macs, macOS 11 or later. You
need the Xcode command line tools (`xcode-select --install`); then the same `cargo`
commands build it, with nothing else to install. Without `FEATHERPLAY_HOME`, settings go in
`~/Library/Application Support/featherplay`, the cache in `~/Library/Caches/featherplay`
and the log in `~/Library/Logs/featherplay`. There's no app bundle or release yet: run the
binary from `target/`. `docs/macos.md` lists what macOS does its own way. Run the tests as on
Linux, with `--profile ci` and `FEATHERPLAY_PIXELS=unchecked`, as CI's `macos` job does.

Without a Mac, run the **macOS look** workflow by hand (Actions › macOS look › Run workflow,
or `gh workflow run macos-look.yml`). It draws the main pages with `--snapshot --fixtures`,
dark and light, at 1100, 1568 and 2560 px wide and once at Retina scale, starts the app for
a few seconds and captures the runner's screen. The images and the app's log are the run's
`macos-look` artifact (`gh run download <run> -n macos-look`). Its `debug` input opens a
tmate shell on the runner when a step fails, open only to the SSH keys on your GitHub
profile; CI's `macos` job keeps the window tests' images as `test-shots-macos`.

`scripts/linux-check.sh` runs `cargo check` and clippy for `x86_64-unknown-linux-gnu`, on
Linux or in WSL: a quick check before a push.

## Tests

```
RUSTFLAGS="--cfg ci" cargo nextest run --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p featherplay --features gpu --all-targets -- -D warnings
cargo fmt --all --check
```

CI runs the same checks, plus `cargo deny check bans licenses sources` against `deny.toml`.
The advisories (known vulnerabilities, unmaintained and yanked crates) change with the
RustSec database, not with the code, so `.github/workflows/advisories.yml` checks them on
the changes that touch a `Cargo.toml`, `Cargo.lock` or `deny.toml`, and every day, when a
failure opens an issue instead of failing the run. On pushes and pull requests CI uses
nextest's `ci` profile, which leaves out the slow frame-cost and CPU-time ceilings. The
weekly run's and `release.yml`'s x64 tests run everything; `release.yml`'s ARM64 job uses the
`ci` profile too. A push runs nothing else: the Linux rigs in `scripts/rig/` (the sound
output, the app on a real X11 and Wayland desktop, and the AppImage in several distributions'
containers and on a bare Ubuntu 22.04 with no network, D-Bus or keyring, as the AppImage
catalog tests it), the Linux suite and the ARM64 build are `release.yml`'s, and every workflow
can be run by hand from the Actions tab for the whole matrix.

All of those are debug builds, and the frame-cost tests check their millisecond limits in
optimised builds only (a debug build checks what they repaint, not what it costs). The run
that holds the limits is `cargo nextest run --release -p featherplay --profile ceilings`, on
an otherwise idle Windows machine; it is one of the release checks in `RELEASING.md`.

The tests need [cargo-nextest](https://nexte.st), because it runs each test in its own
process: Slint allows one platform per process, and most app tests install the offscreen
one, so plain `cargo test` fails them. `--cfg ci` skips the tests that open an audio device
(`RELEASING.md` runs those by hand). Tests that write files isolate themselves in a fresh,
empty folder of their own under `target/tmp` (cleaned up on pass; a failed app test's stays),
so they neither skip when `FEATHERPLAY_HOME` is unset nor read settings from a home you ran
the app in.

Each crate's integration tests are one program: `apps/featherplay/tests/app/` and
`crates/*/tests/it/`. Add a new test file as a module of that program. The timing tests
(frame costs, CPU time, memory) run one at a time; `.config/nextest.toml` lists them. To run
one test:

```
cargo nextest run -p featherplay -E 'test(name)'
```

Code that reads outside input (a reply from a service, a lyrics file, a client's bytes) has
property tests next to its example tests, with [proptest](https://proptest-rs.github.io/proptest/),
a dev-dependency of the crates that use it: any input gives a value or an error and never a
panic, plus what the parser promises about a good one. A `proptest-regressions/*.txt` file
holds the inputs that once failed, so they run first every time; commit it with the fix.

The window tests share their helpers in `apps/featherplay/tests/app/support.rs`. Find and
press things by their accessible label (`support::label`), not at coordinates copied from
the `.slint` files, so a restyle doesn't break the test. `Scene::settle` waits for loads but
moves no clock: on a frozen clock, a load that hangs on a timer (the lyrics lookup starts a
second after it's asked for) needs `support::settle_in_frames`, and a `settle` that runs out
its minute fails the test.

The same commands work on Linux. There, use nextest's `ci` profile (`--profile ci`), as CI
does: the frame-cost and CPU-time ceilings were set on Windows, and the CPU-time ones count
thread cycles, which only Windows reports. Run the tests under a session bus of their own,
as a desktop has one, with the Noto fonts (`fonts-noto-core`, `fonts-noto-cjk`,
`fonts-noto-color-emoji`) for the titles in other scripts:

```
dbus-run-session --config-file=scripts/test-session-bus.conf -- cargo nextest run --workspace --profile ci
```

That bus starts nothing, so the tests find what CI's runner has (no keyring, notification
daemon or portal) on any desktop. With the stock bus (`dbus-run-session --`) on a desktop
that runs GNOME Keyring, each call to the keyring waits 25 s for an answer that never comes,
and one sign-in test takes over a minute. Linux has no Segoe UI Variable, so the pixel checks that measure text in the body
font would fail: `FEATHERPLAY_PIXELS=unchecked` makes them save their images (to
`FEATHERPLAY_TEST_SHOTS`) and skip those checks. The tests of Windows-only parts (the
single-instance mutex, the registry's browser policies, the tray's mini player placement,
case-insensitive install folders, the exclusive open of temp files, thread cycle counts) are
left out of the Linux build or ignored there, with the reason.

### Live tests

Tests that talk to YouTube Music, YouTube, LRCLIB, Lyrictified, Unison or GitHub are `#[ignore]`d, so CI never
runs them. Run them by hand with `--ignored`, and with `FEATHERPLAY_HOME` set to a dev home
of your own:

```
FEATHERPLAY_HOME=<your dev home> cargo test -p featherplay-streams --test it -- live:: --ignored --nocapture
FEATHERPLAY_COOKIES_FILE=<file with a Cookie header> cargo test -p featherplay-ytm --test it -- --ignored
```

The `ytm` tests need a signed-in session: `FEATHERPLAY_COOKIES_FILE` names a file holding a
`Cookie` header copied from a signed-in browser. Debug builds of the app read the same
variable before Credential Manager. Use it to run a dev build signed in: a dev build that
signs in through its window writes the same Credential Manager entries as your installed
featherplay, whatever `FEATHERPLAY_HOME` says. A few of these tests write and undo (a like,
then back; a playlist made and then deleted), so use a second Google account, never your
main one, and don't run them in a loop. The `live_record_*` tests save raw responses for new
fixtures into `FEATHERPLAY_RECORD_DIR` and skip, saying so, when it isn't set.

The ignored tests that start WebView2 or the installed browsers for the sign-in (no Google
page, no account) run weekly and by hand in `.github/workflows/windows-live.yml` on Windows,
and in the Linux desktop rig (`scripts/rig/desktop/live.sh`). By hand:

```
FEATHERPLAY_HOME=<a test home> cargo nextest run -p featherplay-platform --lib --run-ignored only --no-capture -E 'test(/^windows::webview::tests::live_/) | test(this_pc) | test(live_browser)'
FEATHERPLAY_HOME=<a test home> cargo nextest run -p featherplay --lib --run-ignored only --no-capture -E 'test(live_browsers)'
```

On a PC whose policy turns a browser's DevTools off, point `FEATHERPLAY_PIPE_TEST_BROWSER` at
another Chromium-based exe; the browser tests start only that one.

### Offscreen snapshots

To see a UI change without opening the window, render a page offscreen to a PNG:

```
./target/debug/featherplay --snapshot album --fixtures --theme dark --out <a scratch folder>/album-dark.png
```

`--fixtures` uses the recorded, scrubbed responses in `crates/ytm/tests/fixtures`;
`FEATHERPLAY_FIXTURES=demo` uses the demo set the README's images come from. The pages are
listed in `PAGES` in `apps/featherplay/src/snapshot/table.rs`, and the other flags (`--size`,
`--queue`, `--drawer`, `--volume-popup`, `--hover`, `--press`, `--hold-loading`, ...) in the
usage line of `apps/featherplay/src/main.rs`; `apps/featherplay/ui/README.md` explains them.
The window lays out down to 480 px wide, so check a layout change at a narrow `--size` too
(below 952 px Up next is a sheet, below 560 the sidebar a drawer). For a UI change, attach a
before and after in dark and light to the pull request. A change to colours also gets a small
theme matrix: `--palette catppuccin-latte` and `--palette nord` (a light and a dark theme)
next to the Default in dark and light, on `home` and `settings-window-themes` (the Theme
row's gallery open); one to the player bar also `--visualizer blocks` and `--visualizer
line`. The offscreen renderer draws no blur, so Frosted glass under a theme needs a look
in a real window drawn by the graphics card.

Recorded fixtures must be scrubbed before they're committed: no account name, email, channel
ID or personal playlist titles.

## Moving to a new Rust

`rust-toolchain.toml` names one Rust version, so a new stable release (every six weeks)
changes nothing until someone moves to it, and new Clippy lints or Cargo changes can't break
CI in the middle of other work. Moving is its own small change, never part of a release:

1. Set `channel` in `rust-toolchain.toml` to the new version, and fix what its Clippy and
   rustfmt ask for in the same branch.
2. Run the checks of `RELEASING.md` step 2 on it: fmt, clippy, the tests and the doctests,
   and the release ceilings (`--profile ceilings`) on an idle Windows machine. In WSL or on
   Linux, `scripts/linux-check.sh` and the tests with `--profile ci`.
3. Push the branch and run CI on it by hand (Actions > CI > Run workflow, or
   `gh workflow run ci.yml --ref <branch>`): a manual run has every job, the ARM64 one and
   the three Linux rigs included.
4. Run a release dry run on the branch (`gh workflow run release.yml --ref <branch>`). It
   runs the whole x64 suite and builds every release file, failing an exe over 40 MB or a
   Linux binary over 37 MB; compare the sizes in its log with the last release's, and look
   into a jump of more than a few hundred KB before merging.
5. Merge it as `build: Rust X.Y.Z`, when no release is being prepared.

## Budgets

featherplay exists to be light, so these limits hold for every change:

- The release `featherplay.exe` (with the `gpu` feature) is at most 40 MB, and the Linux
  binary at most 37 MB.
  `release.yml` fails a release over either.
- Paused, stopped, minimised or hidden, it uses at most 0.012 % of the machine's CPU, so
  nothing may run a timer or an animation then (`apps/featherplay/tests/app/paused_idle.rs`).
  Playing, at most 0.2 %.
- Private memory while playing stays under 150 MB (`apps/featherplay/tests/app/memory.rs`).

## The website

The site is Astro, in `site/`, built with pnpm:

```
cd site
pnpm install
pnpm dev        # a local server with reload
pnpm build      # into dist/
pnpm unit       # Vitest
pnpm test       # Playwright, against a fresh build
pnpm budget     # page weight, after a build
```

`.github/workflows/site.yml` runs the same build, unit tests, budget and browser tests.

## Commits

[Conventional Commits](https://www.conventionalcommits.org/), as in the history: `feat`,
`fix`, `docs`, `test`, `style`, `build`, `ci`, `chore`, with a scope when it helps, such as
`fix(ui): ...` or `feat(site): ...`. Say what changed for someone using featherplay, in
plain words.

## Translations

featherplay ships in English and Português (Brasil). Every string it shows, in the window and from the Rust side
(toasts, errors, the tray menu), is in one gettext catalogue, so a language is one `.po`
file. Translations are made by people, never by a machine.

The files are in `apps/featherplay/po/`:

- `featherplay.pot`, the template: every string in English. Don't edit it by hand.
- `<lang>/LC_MESSAGES/featherplay.po`, one per language. The folder name is the language's
  BCP 47 tag: `de`, `fr`, `pt-BR`, `zh-Hant`.
- `qps-ploc/`, a test language that shows every string in brackets (`[Home]`), for spotting
  strings that aren't translated or don't fit. It's generated, and only debug builds have it.

Adding a language is adding its `.po` file: the build bundles every
`po/<lang>/LC_MESSAGES/featherplay.po` it finds, into the window's strings and the Rust
side's alike, with nothing to register. To start one:

1. Copy `featherplay.pot` to `apps/featherplay/po/<lang>/LC_MESSAGES/featherplay.po`, or let
   your tool make it (Poedit: File > New from POT/PO File; GNU gettext: `msginit`).
2. In its header, set `Language`, the `Plural-Forms` line for your language, and
   `X-Language-Name`, the language's name in itself, as Settings lists it
   (`"X-Language-Name: Deutsch
"`).
3. Translate the strings. Keep the placeholders: `{}` takes the values in order, `{0}` and
   `{1}` by position (you may reorder them), and `{n}` is a plural's count. A `msgctxt` tells
   apart two meanings of the same English word. Leave product names as they are
   (featherplay, Last.fm, ListenBrainz, Discord, YouTube Music).

featherplay picks the language by itself at start-up: the first of the system's languages
it has (Windows' display languages in their order; on Linux `LANGUAGE`, then `LC_ALL`,
`LC_MESSAGES` or `LANG`), by its full tag, a shorter form of it (`pt-BR` finds `pt`) or its
language alone (`pt` finds `pt-BR`), but never in another script (`zh-TW` and `zh-Hant`
don't take `zh-Hans`, nor `zh`, which is Simplified) or the other Portuguese standard
(`pt-PT`, `pt-AO` and Portugal's other regions don't take `pt-BR` or `pt`, which is
Brazilian), and English otherwise, or when English comes first.
Once a language besides English is bundled, Settings > Window shows a Language row:
"System (…)", naming the language that picks, English, and each language by its name. A pick
applies on the spot. A string Rust already put on screen (a toast, the thumb buttons'
tooltips) changes the next time it's shown.

To test it, build and run featherplay (see Building) with `FEATHERPLAY_LANGUAGE=<lang>`,
which shows a bundled language (or `en`) for that run, whatever the setting and the system
say; `FEATHERPLAY_LANGUAGE=qps-ploc` shows the test language in a debug build. `--snapshot`
renders a page in it without a window:
`featherplay.exe --snapshot settings --fixtures --theme dark --language <lang> --out settings.png`.

Then open a pull request with the `.po` file. Partial translations are fine: an untranslated
string shows in English.

When you add or change a string in the code, mark it (`@tr("…")` in `.slint`, `tr!("…")` or
`trn!("…" | "…" % n)` in Rust) and run `apps/featherplay/po/update.sh`. It regenerates the
template and the test language with `slint-tr-extractor`
(`cargo install slint-tr-extractor --version 1.19.1`) and merges the languages with
`msgmerge` when GNU gettext is installed; without it, update each `.po` from the template in
your tool (Poedit: Translation > Update from POT File). The `translations` tests fail while
the template is out of date, or while a string in `ui/` isn't marked.
