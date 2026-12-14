# How featherplay is built

This is a map of the code for whoever maintains it. It says how the parts fit, which thread
does what, and where things are kept on disk. The last part, [Target structure](#target-structure),
was the plan for making the code easier to own and for adding Linux, and all of it is built:
phases 2 to 4 reshaped the code, phase 5 wrote the platform crate's `linux` module, and
phase 6 added the Linux test rigs. Its decisions are listed at its end.

Paths are relative to the repository root. Each module's own doc comment says more than
this file does; when the two disagree, the code is right and this file needs fixing.

## The repository at a glance

| Folder | What's in it |
|---|---|
| `apps/featherplay` | The app: startup, the window and its pages (Rust in `src/`, Slint in `ui/`), the controller, and the app's own tests (`tests/app/`). |
| `crates/*` | Twelve library crates: the music logic, the network clients, the audio engine, the stream resolver, saved state, the integrations, the platform layer and the app's logic that needs no window (the controller crate). None of them uses Slint. |
| `vendor/` | Four patched third-party crates, swapped in through `[patch.crates-io]` in `Cargo.toml`. Each has a `VENDORED.md` that lists its changes. |
| `packaging/` | The Inno Setup installer, the Linux AppImage and archive (`packaging/linux/`), the winget and Scoop manifests, the third-party licence list, and the release signing scripts. |
| `site/` | The website. |
| `docs/` | User-facing docs, such as `docs/local-api.md`. |

The app crate is about 84,000 lines of Rust, its tests included, and 32,000 of Slint. The
crates together have about 101,000 lines of Rust.

## How a click becomes sound

Here is what happens when you click a song row, from the page to the speakers.

### 1. The page sends an action

A page's Slint callback runs Rust on the UI thread. Home's, for example, is in
`apps/featherplay/src/pages/home.rs`. It calls `Ctx::send` (`apps/featherplay/src/app.rs`)
with `Action::Play { tracks, start, radio }`. `Action` is defined in
`crates/controller/src/controller.rs`. The send goes into an unbounded tokio channel, so the
UI never waits.

Before the click there's often a head start. A row the pointer rests on sends
`Action::Prefetch`, and the rows on screen go as `Action::Prepare`
(`apps/featherplay/src/prepare.rs`). The controller then resolves those songs ahead
(`crates/controller/src/controller/streams.rs`), so a click often finds its stream already
there and its first 256 KB already in memory.

### 2. The controller turns it into player inputs

The controller (`crates/controller/src/controller.rs`) runs one loop (`Controller::run`). It
waits on a timer tick, the background results (`Msg`), the integrations' commands
(`UiCommand`), the window's actions (`Action`) and, only while the sleep timer runs, that
timer's next wake (`crates/controller/src/controller/sleep.rs`). `Action::Play` becomes
`Input::PlayTracks` for the player state machine in `crates/core/src/player.rs`.

The player is pure logic, with no I/O. It answers each input with a list of `Effect`s:
`Resolve`, `Load`, `Play`, `Crossfade`, `Scrobble`, `StateChanged` and others. The
controller carries each one out (`Controller::effect`). Results come back as new inputs, so
only the controller loop ever touches the player.

### 3. The resolver chain finds a stream URL

`Effect::Resolve(id)` starts a resolve on tokio (`spawn_resolve` in
`crates/controller/src/controller/streams.rs`). It calls `YtDlpResolver`
(`crates/streams/src/ytdlp.rs`), whose order of steps is in `crates/streams/src/chain.rs`
(`Chain::run`):

1. **The native step** (`crates/streams/src/native.rs`), one InnerTube request made from
   Rust. It asks as the visionOS client first: those answers come without ads before the
   song, and their URLs need no challenges. If visionOS gives no stream, it asks as the
   embedded player's client (`WEB_EMBEDDED_PLAYER`). That client's URLs need YouTube's
   `n` and `sig` challenges solved. They're solved in QuickJS, a JavaScript engine built into
   the exe (`crates/streams/src/js.rs`), with yt-dlp's EJS solver scripts. Each new
   YouTube player is preprocessed once, in a short-lived child process of featherplay
   itself (`--preprocess-player`), and cached. Resolves at once with the same player share
   one loaded copy of it (12 MB), which answers the player's own challenges first.
2. **yt-dlp with the embedded client**, if step 1 failed on our side.
3. **yt-dlp's default clients**. If that fails in a way a newer yt-dlp might fix, it runs
   `yt-dlp -U` and tries once more.

Every step asks without the account. A song refused for its age check ("Sign in to
confirm your age", "this content is age-restricted") is asked once more as the signed-in
account, natively: the music web player's `player` request, made by the ytm crate's
`YtMusic::stream_player` with the session's auth (the controller hands it to the resolver:
`signed_player` in `crates/controller/src/controller/startup.rs`), its challenges solved as
the embedded client's are. That answer ends the resolve, and the song is asked so at once
for a while. Signed out, or with an account that isn't age-verified, the resolve fails at
once (`ResolveError::AgeRestricted`) and a toast says why. The same signed-in native step
also runs when an anonymous lookup hits YouTube's bot check ("Sign in to confirm you're not a
bot", `bot_check_step`): once it succeeds, the chain remembers the bot-checked route for 30
minutes and skips anonymous lookups until that window ends or `Chain::route_changed()` clears
it (when the proxy or DoH setting changes). Signed out, or if the signed-in lookup is still
blocked, `ResolveError::BotCheck` stops playback with a notice instead of skipping through the
queue. yt-dlp never gets the cookies.

The chain also handles ad gates. A URL with ads before the song is refused until they could
have been skipped, so the chain waits that out, or races steps 1 and 2 when the player is
waiting. It remembers songs and clients that were refused, and skips them for a while. The
module docs in `chain.rs` give every rule.

yt-dlp and Deno (which yt-dlp needs) are downloaded on the first run. See
[Helpers](#the-helpers-yt-dlp-and-deno).

The answer is a `ResolvedStream` (`crates/streams/src/lib.rs`): the URL, the format (itag
251 Opus/WebM or 140 AAC/MP4), its length, expiry and loudness. It returns to the
controller as `Msg::Resolved`, and on to the player as `Input::Resolved`. A video with
several audio tracks (its original voices and YouTube's dubs) has each format once per
track; every step takes the original's (`AdaptiveFormat::track_rank` natively,
`Quality::ytdlp_formats` for yt-dlp), even when a dub is listed first or is the default.

### 4. The download

The player answers with `Effect::Load` and then `Effect::Play`. The controller calls
`AudioEngine::load` (`crates/audio/src/engine.rs`), which sends a message to the engine
thread.

The engine makes a voice for the track (`crates/audio/src/voice.rs`). Its decoder thread
opens the stream (`crates/audio/src/media.rs`). An HTTP stream is fetched in 1 MiB `Range`
requests into a temp file in `{cache}/tmp`, readable while it downloads
(`crates/audio/src/download.rs`, with `crates/audio/src/http.rs`). A plain GET is throttled
to about twice real time, and range chunks aren't. A start already fetched into memory
(`crates/audio/src/head.rs`) is used without a request.

### 5. The decoder

`crates/audio/src/decoder.rs` decodes as soon as the first fragment is there, before the
download ends. AAC in MP4 uses symphonia. Opus in WebM uses the vendored `opus-decoder`
behind symphonia's decoder trait (`crates/audio/src/opus.rs`). The decoder thread stays
about 1.5 s ahead of playback and does all the blocking work, so the audio callback never
waits on the network. Each track gives exactly its own samples: the codec's delay at the
start and the encoder's padding at the end are dropped (an MP4's edit list; a WebM's
pre-skip and its last block's `DiscardPadding`), so songs that join in the album join here.

### 6. The sound chain

In order, from the decoded samples to the device:

1. **Skip silence** (`crates/audio/src/silence.rs`), on the decoder thread. It drops
   silent blocks before they reach the ring and tells the reader how much went, so the
   position stays in track time. A separate scan (`crates/audio/src/scan.rs`) finds the
   silences of the whole track for the seek bar's marks.
2. **The ring**, a lock-free buffer between the decoder thread and the audio thread
   (`voice.rs`).
3. **Speed** (`crates/audio/src/stretch.rs`), a time-stretcher that keeps the pitch. At
   1.0x it passes samples through untouched, and a voice holds none until the speed first
   leaves 1.0x: the engine thread makes one then and hands it over, as the audio thread
   never allocates (`VoiceShared::offer_stretch`).
4. **Per-voice gains** (`RingSource` in `voice.rs`): the song's level for "Match song
   volumes" (from the stream's loudness), the **crossfade** gain, and a short de-click ramp
   on pause, stop and skip.
5. **The mixer** (`crates/audio/src/mix.rs`) adds the current voice and any voice fading out,
   a block at a time; a voice that ends goes back to the engine thread to be dropped.
6. **The master bus** (`crates/audio/src/dsp/mod.rs`): the **equalizer**
   (`crates/audio/src/dsp/eq.rs`, `crates/audio/src/dsp/biquad.rs`), the **compressor**
   for "Even out loudness" (`crates/audio/src/dsp/compressor.rs`), the volume, and a safety
   **limiter** (`crates/audio/src/dsp/limiter.rs`) while the equalizer or compressor is on.
   After it, while the player bar's visualizer draws, the bus writes the mix as mono into the
   visualizer's tap (`crates/audio/src/scope.rs`: a ring of atomics, the volume taken back
   out); off, the tap is one relaxed load per block. The window reads the ring through a
   `Scope` (a lazily initialized FFT into pitch-spaced bands with high-frequency tilt that rise
   at once and fall slowly, with hanging peak caps and bass energy, or a phase-locked,
   triangle-downsampled waveform with auto-gain) on a 30 fps clock in
   `apps/featherplay/src/visualizer.rs`, which runs only while the visualizer is on, there's
   motion, a song plays and the window shows (and while bars, peak caps, bass glow or the line
   fade settle to rest on pause), and writes the bars' heights, peak caps and bass
   energy (left to right from bass to treble) or the line's points into models for
   `ui/bar_scope.slint`, which draws them as plain rectangles across the player bar, behind the
   controls and clipped to the bar's rounded shape (a path set anew each frame opened a 64 MB
   GPU heap at 4K). How many there are follows the player bar's width (`BarScope.span`).

Settings reach the audio thread as atomics. Nothing on that thread waits for a lock (a
gapless join only tries one), allocates or does I/O.

**Gapless joins.** Once the album's next song is preloaded, the player names it
(`Effect::JoinNext`, `AudioEngine::join_next`). When the current voice runs out, its
`RingSource` goes on into the preloaded voice on the next sample, and the engine sends
`AudioEvent::Joined` instead of `Ended`; the player moves on without a `Load`. Without a
join (another album, shuffle, Repeat One, skip silence on, a preload not decoded yet) the
track ends and the next one loads as before, a few ms to one device buffer later.

### 7. The output device

`crates/audio/src/devices.rs` opens the device through cpal (WASAPI on Windows), with a
buffer of about 50 ms. The output thread joins Windows' "Pro Audio" scheduling class
(`featherplay_platform::thread`). When the output starts, the engine sends
`AudioEvent::Started`. The controller turns it into an input, the player emits
`TrackStarted`, and the log gets a "first sound … ms after the load" line that breaks the
wait down step by step.

### 8. Back to the window

After each change the controller sends `UiEvent::Player` with a `PlayerState`. Its Up next
(`upcoming`) is a `SharedTracks` (`crates/controller/src/controller/interface.rs`), a shared
slice of the queue's own entries (`Queue::shared`; the queue copies them before a change
while a state still holds them): the controller sends the same one again while the queue
still matches it, so a pause or a seek copies no track, neither do the window's copies of
the state, and a long queue is held once. The
`events` callback in `UiLink` posts it to the UI thread with
`slint::invoke_from_event_loop`. There, `on_event` (`apps/featherplay/src/app.rs`) updates
the bar, the queue panel, the pages and, through `apps/featherplay/src/bar.rs`, the media
controls and the tray (`apps/featherplay/src/shell.rs`).

The song lists hold no rows of their own. Up next's model (`UpNext`,
`apps/featherplay/src/queue_panel.rs`) makes each row from those shared tracks as Slint asks
for it; a page's list (`TrackList`, `apps/featherplay/src/pages/content.rs`, its model
`pages/list_rows.rs`) makes its rows from its tracks, which it shares with the song menu
(`song_menu::share`: Liked songs on the Library page and as a playlist hold their songs once).
Both keep only the covers of the rows on screen and 60 either side, from the rows the list
says it shows (`ShownRows`, through `apps/featherplay/src/prepare.rs`), so a list of thousands
scrolled through doesn't keep every cover it passed; 30 s hidden, only the rows on screen keep
the covers the GPU drew (`memory::let_go_of_kept`).

The frame lays itself out by the window's width (`apps/featherplay/ui/app.slint`), down to
480 px: the full sidebar, the icon rail below 1100 px and a drawer from the top bar's menu
button below 560; Up next as a panel beside the page, or a sheet above the bar where the
rail, the panel and a page's least width don't fit side by side (under 952 px). The player
bar gives up its groups in turn below 960 px (`apps/featherplay/ui/bottom_bar.slint`).
`apps/featherplay/ui/README.md` has the widths and the rules.

On Windows the window draws its own title bar: the row at its top (`apps/featherplay/ui/top_bar.slint`)
takes the caption's place. `crates/platform/src/windows/window/title_bar.rs` subclasses the
window: `WM_NCCALCSIZE` takes the caption out of the frame (the borders, corners, shadow and
resize edges stay Windows'), and `WM_NCHITTEST` answers with the pure `title_hit`
(`crates/platform/src/common/window.rs`) from the row's controls, which
`apps/featherplay/src/title_bar.rs` reads from the window (`AppWindow.caption-hits`): the free
space is the caption (drag, double-click, the window menu, Aero Snap), the top band resizes, and
the window buttons are Windows' own buttons to it (Snap layouts on maximise). Their pointer
messages arrive as non-client ones; the subclass turns them into the hover and press the row
draws, and the click into the system command. Settings > Window > Title bar switches to Windows'
caption and back, live.

On Windows 11 (22H2 and later), `apps/featherplay/src/backdrop.rs` sets DWM's Mica or Mica Alt
backdrop under the main window (`platform::window::backdrop`), falling back to Solid while
Transparency effects are off or a contrast theme is on. The sign-in window follows that same
background live; the floating borderless popups (mini player and quick search) follow Mica or
Mica Alt when picked, and on Solid use Windows' transient Acrylic (`DWMSBT_TRANSIENTWINDOW`)
while Frosted glass is active so those separate windows blur what sits behind them on the
desktop. It also keeps `Theme.frosted` (Settings > Window > Frosted glass) and
`LyricsData.effects` (Settings > Lyrics > Lyrics glow and depth) in sync with GPU drawing and
Windows' contrast theme. For the cover-following accent
and Now playing's blurred background, `apps/featherplay/src/follow.rs` extracts a palette on
tokio's blocking pool (`apps/featherplay/src/follow/colour.rs`) and builds the blurred row bank
on a persistent worker pool (`apps/featherplay/src/follow/backdrop.rs`, consumed by the
vendored Skia renderer's changes 24, 25, 32 and 59).

The colour themes (Settings > Window > Theme) live in `apps/featherplay/src/palettes.rs`: each
built-in palette as a `Def` of `0xRRGGBB` colours, the user's theme files (`.toml` in
`Paths::themes`, parsed there: read off the UI thread, at start beside the window's making
(`settings::read_at_start`, waited for before the first frame) and on the blocking pool when
Settings opens, half a second after the window comes back and on Reload, and read again only
when a file's change time or size moved; no watcher; regular files up to 64 KB), and the contrast floors both are checked against (`problems`). `apply`
puts a palette on `Theme.palette` (`ThemePalette` in `ui/theme.slint`) and turns
`Theme.themed` on: the surface and text tokens read it, the overlays take its `ink` through
`Theme.over`, and Frosted glass takes its surfaces at the Default's alphas. The Default theme
has no palette. Settings' row and gallery are `apps/featherplay/src/pages/settings/window.rs`.

## Threads and how they talk

| Thread or runtime | Owns | Started in |
|---|---|---|
| Main thread (Slint's event loop) | The window, pages, `Ctx`, covers shown, the tray icon, media controls, taskbar buttons, hotkeys, and the windows that exist only while they show: the mini player (placed by `apps/featherplay/src/popup.rs` beside the tray icon's click, or, for a click in the hidden icons' flyout, in the work area's corner at the notification area's end of the taskbar, which `platform::window::taskbar` finds; expanded to its lyrics, it mirrors the main window's `LyricsData` into its own, sharing the line models, and the lyrics' timers serve it as a view on screen: `mini::sync_lyrics`, `mini::progress_changed`), the quick search box (`apps/featherplay/src/quick_search.rs`, centred by the size its window really got) and the desktop lyrics' strip (`apps/featherplay/src/desktop_lyrics.rs`) | `app::run`, `run_window` (`apps/featherplay/src/app.rs`) |
| `featherplay-controller` | The controller loop: the player, the music API client, the resolver, the audio engine handle, settings, scrobblers | `app::run` |
| The shared tokio runtime (multi-thread, at most 4 workers, `featherplay-tokio`) | Every async task: the controller (run with `block_on` on its thread), resolves, audio stream downloads, API calls, the UI's page loads (`Ctx::load`), cover fetches, the local API server. Cover decoding and audio chunk writes run on its blocking pool. | `app::run` |
| `featherplay-audio` | The engine: voices, the output device, `AudioEvent`s (invoking the controller's sink directly and sharing `featherplay-tokio` for downloads) | `crates/audio/src/engine.rs` |
| `featherplay-decode-<n>`, `featherplay-scan-<n>` | One decoder per loaded track; one silence scan per track | `crates/audio/src/voice.rs`, `crates/audio/src/scan.rs` |
| cpal's output thread | The audio callback: ring to mixer to bus to device | `crates/audio/src/devices.rs` |
| `player-js` | One QuickJS run: a player loaded for the resolves waiting on it, or a load | `crates/streams/src/js.rs` |
| `featherplay-discord` | Discord's blocking IPC | `crates/controller/src/presence.rs` |
| `featherplay-proxy` | Asks WinHTTP for a proxy script or auto-detection | `crates/proxy/src/lookups.rs` |
| `featherplay-log` | Appends log lines to the file | `crates/controller/src/diagnostics.rs` |
| `featherplay-writes` | The saves nobody waits for (the lyrics' choices, listening stats play lines, the sidebar's records: what was opened and played lately, what was removed from Home's Shortcuts and what the pins name; the session's position every 10 s of playback, the whole session when the queue changed), one after another in the order they were made; started by the first | `crates/controller/src/task.rs` |
| `featherplay-gpu` (Windows, `gpu` build) | Makes the wgpu instance, adapter, device and queue and warms Skia's D3D12 pipelines off the UI thread ahead of the first frame and on restore after the 30 s release | `vendor/i-slint-renderer-skia/wgpu_30_surface.rs` (`prepare_gpu`, called from `apps/featherplay/src/app.rs` and `apps/featherplay/src/memory.rs`) |
| `featherplay-endsession` | A hidden window that hears Windows' end-of-session messages and second launches (to show the window, or with `--quick-search` to open the quick search box) | `crates/platform/src/windows/session_end.rs` |
| ksni's thread (Linux) | The tray icon's StatusNotifierItem and menu on the session bus; their events go to the main thread with `slint::invoke_from_event_loop` | `crates/platform/src/linux/tray.rs` |
| global-hotkey's thread (Linux, X11) | The hotkeys' key grabs. global-hotkey takes one event handler per process, so featherplay installs one that looks each press up among the keys registered now (`ROUTES`): the three hotkeys send a `UiCommand`, the quick search's key opens the box | `crates/integrations/src/hotkeys.rs` |
| `featherplay-signin`, `featherplay-browser-signin`, `featherplay-browser-pipe` | The WebView2 sign-in (Windows), with its own COM apartment and message loop; the browser sign-in and (Windows) its DevTools pipe. The browser sign-in thread starts the browser plainly and waits for the user to close it (15 minutes at most; on Linux until the profile's lock is let go too), then on Windows starts it headless on the same profile with the pipe, and on Linux reads the profile's cookie database from disk | `crates/platform/src/windows/webview.rs`, `apps/featherplay/src/pages/sign_in/browser.rs`, `apps/featherplay/src/pages/sign_in/browser/cdp.rs`, `crates/platform/src/linux/browsers/cookies.rs` |
| `featherplay-instance`, `featherplay-session-end`, `featherplay-spawner` (Linux) | The single-instance socket, which a second launch asks to show the window or, with `--quick-search`, to open the quick search box; `SIGTERM` and `SIGHUP`, which close the app as Windows' end of session does; the thread the helpers start on, so the kernel ties them to the app | `crates/platform/src/linux/instance.rs`, `crates/platform/src/linux/session_end.rs`, `crates/platform/src/linux/process.rs` |

There are also short-lived threads, such as opening the log folder and registering the app's
identity. And there are child processes: yt-dlp, Deno, and featherplay itself with
`--preprocess-player`.

They talk like this:

- **Window to controller:** `Action`s on an unbounded tokio channel (`UiLink::actions`).
- **Integrations to controller:** `UiCommand`s (`crates/integrations/src/lib.rs`) on another
  unbounded channel (`UiLink::commands`). The media card, taskbar buttons, tray, hotkeys and
  local API all send these. Unbounded means a window procedure or WinRT callback never blocks.
- **Controller to window:** `UiEvent`s through `UiLink::events`, a closure that calls
  `slint::invoke_from_event_loop`. It must not block.
- **Background work to controller:** `Msg` on the controller's own channel. Tasks never touch
  the controller's state directly.
- **Controller to engine:** method calls that send a std channel message to the engine
  thread. Play, pause and volume are atomics the audio thread reads directly.
- **Engine to controller:** `AudioEvent`s, sent directly into the controller's channel from the engine's sink.
- **UI loads:** `Ctx::load` runs work on tokio and applies the result back on the UI thread.
  Nothing on the UI thread blocks on the network.
- **Shared data:** the `Catalog` (`crates/controller/src/catalog.rs`) is the current data
  source (signed-in API, visitor, or fixtures). The UI and the controller both hold it.
- **The library's writes from the pages:** Save to library and Subscribe
  (`apps/featherplay/src/saves.rs`) go through `Ctx::load` with the `Catalog`'s source, one
  write per press: the control switches at once and back on failure. What changed this run
  is laid over the Library page's and the sidebar's lists as they're fetched, until the
  service lists it. Copy link (`apps/featherplay/src/share.rs`) builds each kind's link with
  `featherplay_controller::link::share_link`, the inverse of the link parser.

## The crates

| Crate | Package | What it does | May depend on |
|---|---|---|---|
| `crates/core` | `featherplay-core` | Pure logic: the track model, the queue, the player state machine, scrobble rules, the session cookie rules and `cookie:` header both sign-ins use (`session`), translations (`tr!`) and the matching of the user's languages to the bundled ones (`i18n::best_match`). No I/O. | serde only |
| `crates/platform` | `featherplay-platform` | Everything that talks to the OS, one module per OS (`windows`, `linux`, `macos`), and which features an OS lacks (`supports`), among them the entry that starts featherplay at sign-in (`autostart`: the HKCU `Run` value, or the XDG autostart file). Phase 2 moved the OS code into it and phase 5 wrote the `linux` module ([Target structure](#phase-2-a-platform-crate)); what Linux lacks, `supports` reports. | core |
| `crates/proxy` | `featherplay-proxy` | The proxy every HTTP client, yt-dlp and sign-in browser go through (custom proxy from Settings supporting HTTP/HTTPS/SOCKS4/SOCKS5 with live route tracking and `shared_api_client()`, else the environment, else Windows' settings), DNS redirect checks (`dns.rs`), optional DNS over HTTPS for YouTube hosts (`doh.rs`, "Look up YouTube directly"), and TLS roots with a built-in fallback when a system has no certificate store (`roots.rs`) | platform |
| `crates/store` | `featherplay-store` | Paths, settings (with the desktop lyrics' table), the saved session, the lyrics chosen per song, the local listening stats record (`stats.rs`), secrets in Credential Manager or the Secret Service, the library and silence caches | core, platform |
| `crates/ytm` | `featherplay-ytm` | The YouTube Music client over ytmapi-rs: requests (`crates/ytm/src/api.rs`; the sign-in reads music.youtube.com's page only as far as its client version, `crates/ytm/src/api/page.rs`), parsing (`crates/ytm/src/convert.rs`; what a page says about the library, read by icon and endpoint: each song row's library tokens, an album's or playlist's save toggle and audio playlist, an artist's subscribe button, in `convert/library.rs`), the library writes (`save_playlist_to_library`, which saves albums too by their audio playlist, `song_library`, `subscribe`), and the plays reported to the account's history as the web player reports them (`crates/ytm/src/api/plays.rs`; the controller's `controller/history.rs` decides when) | core, proxy |
| `crates/streams` | `featherplay-streams` | The stream resolver: native step, QuickJS, yt-dlp, the helper downloads | core, proxy, platform |
| `crates/audio` | `featherplay-audio` | The audio engine: download, decode, sound chain, output | core, proxy, platform |
| `crates/lastfm` | `featherplay-lastfm` | Last.fm: signing, auth, scrobbles, the offline queue | core, proxy |
| `crates/listenbrainz` | `featherplay-listenbrainz` | ListenBrainz: now playing, listens, token checks | proxy |
| `crates/lyrics` | `featherplay-lyrics` | LRC parsing, LRCLIB lookups and its text search ("Choose other lyrics"), lyrics timed by the word from Unison and Lyrictified (TTML and enhanced LRC; off by default), the check that two sources' lines agree (`agree.rs`), and optional batched translation and romanization | proxy |
| `crates/integrations` | `featherplay-integrations` | Hotkeys (the three of Settings and the quick search's), SponsorBlock, Discord and the local API; `UiCommand` and `NowPlaying`, which the platform's tray, media controls and thumb buttons map to and from; the tray's hover text and the track's toast | core, proxy, store, platform |
| `crates/controller` | `featherplay-controller` | The app's logic that needs no window ([Target structure](#phase-3-a-controller-crate)): the controller loop (`controller`, with the sleep timer and its fade in `controller/sleep.rs`), scrobbling (`scrobbler`), listening stats (`stats.rs`, `stats/import.rs`), playlist reordering (`playlist_edit.rs`), Discord presence (`presence`), the data source the pages share (`catalog`) and the recorded `fixtures`, diagnostics (the log, `log!`, crash files, Copy diagnostics), link parsing, the search suggestions' pacing, the update check and download, the detached task helpers, and `Place` (where a pick leads or a queue came from), which the app maps to its pages | core, platform, proxy, store, streams, ytm, audio, integrations, lastfm, listenbrainz, lyrics |
| `apps/featherplay` | `featherplay` | Everything else: startup, the window, pages (including Listening Stats in `src/pages/stats.rs` and `ui/pages/stats.slint`), the window backdrop (`src/backdrop.rs`), cover colour and Now playing's field (`src/follow/`), the UI bridge, the update check's triggers and toasts, sign-in, the perf harness | all of the above, Slint |

The rules: library crates never depend on Slint or on the app; the controller crate not on
winit or `windows` either (only `platform` reaches the OS). `core` depends on nothing of
ours, and `platform` on `core` only (no winit either). Every crate uses the workspace's
exact pins and lints (`Cargo.toml`).

```
featherplay (app) ─┬─ controller ─┬─ lastfm ────── proxy, core
                   │              ├─ listenbrainz ─ proxy
                   │              └─ audio, integrations, lyrics, streams, ytm, store, proxy,
                   │                 platform, core
                   ├─ integrations ─┬─ store ── platform, core
                   │                ├─ proxy
                   │                ├─ platform
                   │                └─ core
                   ├─ audio ─────── proxy, platform, core
                   ├─ streams ───── proxy, platform, core
                   ├─ ytm ───────── proxy, core
                   ├─ lyrics ────── proxy
                   ├─ store ─────── platform, core
                   ├─ proxy ─────── platform
                   ├─ platform ──── core
                   └─ core
```

The vendored crates are `vendor/i-slint-backend-winit` (3 active changes: no SVG renderer; one
menu-event handler for Slint's menus and the tray's), `vendor/i-slint-renderer-skia` (renderer
changes for the software surface, no SVG renderer, changes 16 and 22 keeping Skia's GPU
backend out of a build without the GPU renderer, change 29 for the Windows build's `gpu`
feature (drawing the main window on Direct3D 12 through wgpu, or in software by the setting
or when the GPU can't make a surface, releasing the GPU surface 30 s after the window hides;
a window back after that stays DWM-cloaked until its first GPU frame, 250 ms at most:
`memory::restore_starts`; the mini player, always drawn in software, is cloaked the same way
while it moves and resizes between compact and its lyrics, until its first frame at the new
size: `popup::resize_anchored`),
and changes 46–59 adding a direct DXGI `FLIP_SEQUENTIAL` swapchain with buffer age 2,
empty-dirty-region frame skipping, cached quarter-res frosted bar backdrop, single-pass cached
group blur/glow, downscaled `BackdropBlur` and A8 drop shadows, bounded frosted-popover
opacity layers, idle D3D12 heap compaction (with changes 65 and 67, the frame after it lets
go of every texture the renderer keeps and moves the covers', so emptied heaps go back), and
Skia GPU/CPU/shadow/group-blur cache budgets),
`vendor/opus-decoder` (rustfft in place of a naive DFT) and
`vendor/symphonia-core` (its FFT tables built on first use, not stored in the binary). Each
`VENDORED.md` lists its changes by number.

## Where things live

### Files

`crates/store/src/paths.rs` decides the folders. With `FEATHERPLAY_HOME` set, they are
`{home}/config` and `{home}/cache`. Otherwise they are `%APPDATA%\featherplay` (config) and
`%LOCALAPPDATA%\featherplay` (cache) on Windows, and on Linux the XDG folders
`$XDG_CONFIG_HOME/featherplay` and `$XDG_CACHE_HOME/featherplay` (`~/.config`, `~/.cache`).
`{state}` below, the logs' folder, is `$XDG_STATE_HOME/featherplay` (`~/.local/state`) on
Linux and the cache folder everywhere else. Nothing is created until something is saved.
A file that's missing or unreadable gives the defaults. Otherwise the settings, and the
files added in 0.4.0, are read key by key: a value of the wrong type, out of range or from a
newer version takes that key's default, and the rest are kept. In `settings.toml` that holds
for every setting and for each key of a table such as `[discord_options]`; the log names the
keys it dropped. Every save writes a temp file of its own beside the target and renames it
over (`crates/store/src/atomic.rs`), so two saves at once both land whole; the saves
that nobody waits for (the lyrics' choices, the sidebar's recent list, the session) run one
after another on `featherplay-writes`, so the newer copy lands last.

| Where | What | Written by |
|---|---|---|
| `{config}/settings.toml` | Settings, written by `SettingsFile` on `featherplay-writes` (only the newest of those waiting; sign-in, account switch and sign-out write at once, and the last one at quit); its `[desktop_lyrics]` table holds the strip's switch, size, lock and place, and `[main_window]` where the main window was left (`apps/featherplay/src/window_place.rs` saves it, `crates/controller/src/window_place.rs` decides where it opens) | `crates/store/src/settings.rs`, `crates/store/src/desktop_lyrics.rs`, `crates/store/src/window_place.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/lyrics.json` | The lyrics' timing and the lyrics picked, per song (at most 1,000 songs) | `crates/store/src/lyrics_choices.rs` |
| `{config}/session.json` | The queue and position, restored paused, with a random `queue_tag`, and the positions of the entries Autoplay added (`continued`, left out when none), so Up next's divider comes back. Written whole only when the queue changed since the last whole save (`Queue::revision`), after a failed write, and at quit (on the controller's thread): the controller copies the session and `SessionFile` writes it on `featherplay-writes`, only the newest of those waiting. 0.7.0 and before read it alone | `crates/store/src/session.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/session-position.json` | The index, position, radio, shuffle and repeat (`SessionPosition`) with the `queue_tag` of the `session.json` they belong to: every 10 s of playback with the queue unchanged, only this is copied and written (after each whole save too). Read over `session.json`'s own only when the tags match and the index fits; missing, damaged or stale, it's ignored | `crates/store/src/session.rs`, `crates/controller/src/controller/session_file.rs` |
| `{config}/scrobble-queue.json`, `{config}/listenbrainz-queue.json` | Scrobbles waiting to be sent | `crates/controller/src/scrobbler.rs` |
| `{config}/stats/` | `plays-YYYY-MM.jsonl`: one JSON line per song heard at least 5 s, appended on `featherplay-writes` when left (and optional one-time ListenBrainz listens brought in); read for the Stats page (`apps/featherplay/src/pages/stats.rs`, `apps/featherplay/ui/pages/stats.slint`) | `crates/store/src/stats.rs`, `crates/controller/src/stats.rs`, `crates/controller/src/stats/import.rs` |
| `{state}/logs/` | `featherplay.log` and `featherplay.1.log` (about 1 MB each), crash files | `crates/controller/src/diagnostics/logfile.rs`, `crates/controller/src/diagnostics/crash.rs` |
| `{cache}/covers/` | Cover art, an LRU disk cache | `apps/featherplay/src/covers.rs` |
| `{cache}/library/` | Library lists and the Home feed, per identity (`liked.json`, `songs.json`, `playlists.json`, `albums.json`, `subscriptions.json`: the Artists tab since 0.9.1, `artists.json` before it, still read until the first is saved); the sidebar's and Home Shortcuts' records (`recent.json`, `played.json`, `hidden.json`, `pinned.json`) | `crates/store/src/library_cache.rs`, `apps/featherplay/src/sidebar.rs` |
| `{cache}/streams.json` | Resolved streams kept for the next start | `crates/controller/src/controller/streams.rs` |
| `{cache}/silences.json` | Silences found by skip silence | `crates/store/src/silence_cache.rs` |
| `{cache}/client-version.txt` | The client version of the last session | `crates/store/src/session.rs` |
| `{cache}/quick-search.json` | The quick search's last five picks | `apps/featherplay/src/quick_search.rs` |
| `{cache}/shaders/shaders.dxbc` | Windows, GPU renderer: the shaders FXC compiled for Skia (DXBC), keyed by a hash of their source and options, at most 8 MB; another FXC version starts it over | `crates/platform/src/windows/shader_cache.rs` |
| `{cache}/sidecars/` | yt-dlp and Deno (`FEATHERPLAY_SIDECARS_DIR` overrides this in every build, release builds included) | `crates/streams/src/sidecars.rs` |
| `{cache}/resolver/` | The native resolver's `state.json` and preprocessed players (`players/`) | `crates/streams/src/native.rs` |
| `{cache}/yt-dlp-cache/`, `{cache}/deno-dir/` | The helpers' own caches | `crates/streams/src/ytdlp.rs`, `crates/streams/src/sidecars.rs` |
| `{cache}/tmp/` | Audio being downloaded; stale files cleared at start | `crates/audio/src/tmp.rs` |
| `{cache}/updates/`, `{cache}/update-check.json` | A downloaded setup and the last update check | `crates/controller/src/updates.rs`, `crates/controller/src/updates/install.rs` |
| `{cache}/webview2/`, `{cache}/signin-*` | The WebView2 sign-in profile; a browser sign-in's temporary profile (on Linux, a Snap's or a Flatpak's is `featherplay-signin-*` in `~/snap/<name>/common` or `~/.var/app/<app id>/cache`, which its sandbox reaches) | `apps/featherplay/src/pages/sign_in.rs`, `apps/featherplay/src/pages/sign_in/browser/profile.rs`, `crates/platform/src/linux/browsers.rs` (`Sandbox::profiles`) |

Outside these folders, **Start when you sign in** keeps one entry the system runs at
sign-in (`crates/platform/src/windows/autostart.rs`, `crates/platform/src/linux/autostart.rs`):
the `featherplay` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (Windows'
Startup apps turn it off in `...\Explorer\StartupApproved\Run`), or
`$XDG_CONFIG_HOME/autostart/dev.candygoogy.featherplay.desktop`. Each starts featherplay with
`--autostart`. Whether it's on is read from there, never kept in the settings, and every
start repoints an entry left at an old path (`apps/featherplay/src/autostart.rs`).

### Credentials

Secrets are kept in Windows Credential Manager under the service `featherplay`
(`crates/store/src/secrets.rs`): the YouTube Music cookie header, the Last.fm session, your
own Last.fm API key and secret if you set them, the ListenBrainz token, the local API
token and a proxy's user name and password. A credential holds at most 2,560 bytes, so long
values are split across entries (`key`, `key#1`, …). Entries use `Local` persistence, so
they never roam to other PCs.

On Linux they're kept by the Secret Service (GNOME Keyring, KWallet) in the default
collection, split the same way (`crates/platform/src/linux/credentials.rs`,
`zbus-secret-service-keyring-store`). The service is asked once per run; with none on the
session bus, `supports(Feature::SecretStorage)` is false, every secret is refused, and a
sign-in lasts for that run only: the sign-in page and Settings say so, and so does a toast
after a sign-in. Nothing is ever written to a plain file instead.

Dev builds can read the cookie header from a file named by `FEATHERPLAY_COOKIES_FILE` instead
(see `apps/featherplay/src/main.rs`).

The Last.fm API key and the Discord client ID for official builds are compiled in from
environment variables (`option_env!` in `crates/controller/src/scrobbler.rs` and
`crates/controller/src/presence.rs`). A build without them still works: Last.fm accepts a
user's own API key (Settings > Scrobbling > API settings) and Discord accepts a user's own
Custom app ID (Settings > Discord).

### Logs and Copy diagnostics

Every `log!` line, and every `log` record from the crates, is redacted and written to
`{state}/logs/featherplay.log` by the `featherplay-log` thread
(`crates/controller/src/diagnostics.rs`). A panic leaves a crash file beside it. Settings >
About's "Copy diagnostics" builds a short report (`crates/controller/src/diagnostics/report.rs`):
versions, the output device, which services are on, the proxy, the last helper download and
sign-in save errors, and the last few resolver errors. It says whether you're signed in,
never as whom.

## The helpers: yt-dlp and Deno

On a first run the controller downloads yt-dlp and Deno into `{cache}/sidecars` in the
background (`install_helpers` in `crates/controller/src/controller.rs`). Only a song the
native step can't resolve waits for them.

The versions are pinned in `crates/streams/src/sidecars.rs`, each with its SHA-256, for x64
and ARM64. Each file has a second source: yt-dlp from featherplay's site (the site's build
copies it there, `site/scripts/helpers.mjs`), and Deno from Deno's own download server, with
its own hashes. After installing, yt-dlp updates itself with `yt-dlp -U`: once a day, and after a failure
a newer yt-dlp might fix. Deno stays at its pin.

Two workflows watch the pins. `.github/workflows/sidecar-pins.yml` runs weekly. It opens an
issue when a pin falls behind, and checks that the second sources serve matching files.
`.github/workflows/ytdlp-watch.yml` reads yt-dlp's issue tracker daily for breakage
reports, and compares yt-dlp's latest release with the pin. Both read `sidecars.rs`
directly, and so does `site/scripts/helpers.mjs`. Keep that in mind before moving the pins.

Helper processes start with no console window and are killed with their future
(`hidden_command` in `sidecars.rs`). On Windows the preprocessing child is tied to a
kill-on-close job object (`crates/streams/src/native/players.rs`), so it ends if the app dies.
On Linux every helper is tied as it starts (`platform::process::end_with_app`: the kernel
sends it `SIGTERM` when the app ends, however it ends), and starts on a thread that lives as
long as the app (`spawn_tied`), because the kernel ties a child to the thread that started it.

## Updates and signing

`crates/controller/src/updates.rs` asks GitHub for the latest release (the app's
`apps/featherplay/src/updates.rs` starts the runs and shows the toasts). It does this at
most once a day, at startup, when playback resumes after a check is due, or when you click
"Check for updates". It keeps the answer in `{cache}/update-check.json`. It also looks for
an open "Playback broken" issue from a maintainer, to link from the failure toast.

For the per-user install (told apart from a portable exe by the installer's uninstall key),
`crates/controller/src/updates/install.rs` downloads the new setup into `{cache}/updates/`.
It checks it against the release's `SHA256SUMS.txt`, and that file must carry a minisign
signature (`SHA256SUMS.txt.minisig`) by one of the two public keys built into the app
(`apps/featherplay/keys/update.pub`, `apps/featherplay/keys/update-backup.pub`). The
signature's trusted comment must name that version. If anything is missing or wrong, the
release is only announced, never installed. "Restart to update" runs the setup silently
with `/RELAUNCH`. The setup closes featherplay and starts the new version
(`packaging/windows/featherplay.iss`). A Scoop install is told the Scoop command instead.

On Linux, a copy that runs from an AppImage (the runtime's `APPIMAGE`, in a folder the user
may write: `platform::installer::appimage`) takes the installed copy's place. It downloads
the release's `featherplay-<arch>.AppImage` and checks it the same way. "Restart to update"
writes it beside the running AppImage, flushes it, gives it the old file's permissions and
renames it over the old one (`platform::installer::replace_file`), then starts it once
featherplay has quit. A copy from the `.tar.gz` or a distribution's package only announces
a new version. `packaging/linux/build-linux.sh` makes both Linux files. The AppImage also
carries, in `usr/lib/`, the libraries the window loads that the AppImage excludelist doesn't
expect every system to have (libxkbcommon, libxkbcommon-x11, libxcb-xkb, libXcursor, libXi,
libXrender, libXfixes, libXext), copied from the build image. `patchelf` gives the AppImage's
copy of the binary the RUNPATH `$ORIGIN/../lib`, which its `dlopen` calls search too, and
each library `$ORIGIN`; there's no `LD_LIBRARY_PATH`, which would reach the browser, yt-dlp
and Deno. The `.tar.gz` binary has no RUNPATH and bundles nothing. The x86_64 release binary
is linked with `--icf=all`, which folds identical functions as link.exe's `/OPT:ICF` does
for the Windows exe (`apps/featherplay/build.rs`).

The release itself is in `RELEASING.md`. `.github/workflows/release.yml` builds both
architectures and the installers, writes `SHA256SUMS.txt` and makes a draft. The maintainer
signs `SHA256SUMS.txt` on their own PC with `packaging/sign-release.sh` and uploads the
signature. CI never holds the signing key.

## The local API and Amuse

Both are off by default and listen on this PC only. `docs/local-api.md` is the user guide.

- **Local API** (`crates/integrations/src/local_api/`): an HTTP and WebSocket server in the
  shape of Pear Desktop's API Server, on port 26538. Every request needs a bearer token
  kept in Credential Manager. `routes.rs` has the routes, `ws.rs` the WebSocket, `events.rs`
  the messages, and `gate.rs` the checks on `Host` and `Origin`.
- **Amuse** (`crates/integrations/src/local_api/amuse.rs`): the read-only endpoint Pear's
  Amuse plugin serves, on port 9863. It needs no token, and it answers only the Amuse
  widget's own web page.

The controller drives both (`crates/controller/src/controller/local_api.rs`). The API's
controls come in as `UiCommand`s, like the media keys, and what's playing goes out from
the controller's state.

## Target structure

This part is the plan for phases 2 to 4, and all three are built; phase 5 (the `linux`
module) and phase 6 (the Linux rigs) came after them (see phase 2's status). The goals are:

- Linux becomes "write one module", not "touch 30 files".
- The app crate holds the UI and nothing else.
- No file is so long that it's hard to read.

Phases 2 to 4 don't change what the Windows app does. Behaviour, UI, settings, file formats
and on-disk locations stay the same. Tests may move with their code, but their assertions
don't change.

The [decisions](#decisions-for-these-phases) at the end settle the choices these phases need.

### Phase 2: a platform crate

**Done.** The Windows code is in `crates/platform/src/windows/`, and the workspace builds for
Linux with `linux/` as stubs (CI's `linux` job). Phase 5 then wrote the `linux` module, one
area file at a time, with `supports` turning each feature on as it landed; the stubs left are
for what Linux doesn't have (thumb buttons, the title bar colour, an app registration) or
doesn't do yet (the system's proxy settings, a private heap per QuickJS run). CI's `linux`
job runs clippy and the tests on Ubuntu, on x86_64 and aarch64. Phase 6 added the rigs that
need a desktop session, a sound server or other distributions:
`.github/workflows/linux-rig.yml`, `linux-rig-sound.yml` and `linux-rig-appimage.yml`, each
called from `ci.yml`, with their scripts in `scripts/rig/`.

A new crate, `crates/platform` (`featherplay-platform`), holds everything that talks to the
operating system. It sits low in the graph. It may depend on OS crates and on
`featherplay-core`, but not on Slint, winit or any other featherplay crate.

```
crates/platform/src/
  lib.rs          picks the module with cfg, re-exports its functions and types
  common/         what an area's versions share: plain types, events, logic with no OS calls
  windows/        today's code, moved here
  linux/          stubs in phase 2, the Linux code since phase 5
```

The rules:

- It exposes plain functions and types. Window functions take the window as a
  `platform::window::Handle`, an HWND on Windows (decision 2). The Slint side, finding the
  handle and calling back into the UI, stays in the app's `shell.rs`.
- A trait only where a test needs a fake. Two such seams exist already and stay where they
  are: `NativeWindow` in `apps/featherplay/src/app.rs` (the offscreen tests set a stand-in)
  and `System` in `crates/proxy/src/lookups.rs` (the proxy tests).
- No macOS stubs, but the layout leaves room for a `macos/` module.
- A feature a platform lacks says so: `platform::supports(Feature::TaskbarButtons)` returns
  false, and its functions return an `Unsupported` error rather than doing nothing silently.
  The UI can then hide that setting later. Phase 2 only adds the reporting; Windows supports
  everything it does today.
- `windows`, `webview2-com`, `tauri-winrt-notification` and `windows-native-keyring-store`
  move under `[target.'cfg(windows)'.dependencies]` in every crate.
- CI's `linux` job builds for Linux on every push (since phase 5, clippy and the tests);
  `scripts/linux-check.sh` runs `cargo check` and clippy for `x86_64-unknown-linux-gnu`
  before a push.

**What moves.** This list comes from a `git grep` for `windows::`, `webview2_com`,
`HWND`, `extern "system"`, `creation_flags`, `CREATE_NO_WINDOW`,
`winit::platform::windows`, `std::os::windows`, `souvlaki`, `tray_icon`,
`global_hotkey` and `tauri_winrt`. Every file it found is listed here.

| Today | What it does there | Goes to | Stays behind |
|---|---|---|---|
| `apps/featherplay/src/native.rs` | Title bar colour, opaque surface, repaint on invalidate, window icon, theme change, minimise and is-minimised, display change, live resize, bring forward, press activation, foreground window, global press hook, client origin, frame insets, taskbar button created, work area, popup border, animation setting, clipboard | `platform::window`, `platform::clipboard` | `chrome.rs`: the theme's `slint::Color`s become the plain `Rgb`, and the icon bytes from the app's build script are passed in. `frame_log.rs`: `FEATHERPLAY_FRAME_LOG`, which the paint watch calls around each paint. |
| `apps/featherplay/src/app.rs` | `Win32` impl of `NativeWindow`; `run_window` wires the window hooks | Calls `platform::window` | The trait, and the wiring (it's Slint glue) |
| `apps/featherplay/src/shell.rs` | Finds the HWND through `raw-window-handle`; attaches SMTC, thumb buttons, tray and hotkeys | | All of it, as the Slint side. It hands the platform crate a `window::Handle`. |
| `apps/featherplay/src/popup.rs`, `apps/featherplay/src/mini.rs` | Mini player window attributes (`winit::platform::windows`), placement by the tray, closing on a press elsewhere | Placement and press watching: `platform::window` | The winit attributes hook, under `cfg(windows)`. It names winit types, not Win32 ones. |
| `apps/featherplay/src/instance.rs` | One instance per home: named mutex, finding the running copy's window | `platform::instance` | The key for this run's `FEATHERPLAY_HOME`, the log lines and the start sequence |
| `apps/featherplay/src/endsession.rs` | Hidden window for the end of the session and second launches | `platform::session_end` | |
| `apps/featherplay/src/identity.rs`, `crates/integrations/src/identity.rs` | AUMID, Start menu shortcut, registry entry, `--unregister` | `platform::identity` | The app's startup call |
| `apps/featherplay/src/memory.rs` | Private bytes, heap compaction | `platform::memory` | Releasing the renderer's buffers, and the images hidden items still hold (`flush_stale_images` reads every image item's source, `visible: false` ones too), and, 30 s hidden, its GPU surface and the shown page's covers (Slint) |
| `apps/featherplay/src/diagnostics/clock.rs`, `apps/featherplay/src/diagnostics/system.rs` | Local time (`GetLocalTime`), the Windows version from the registry | `platform::system` | The log and report formatting |
| `apps/featherplay/src/controller/account.rs` (`open_url`), `apps/featherplay/src/pages/about.rs` (open the log folder) | `ShellExecuteW` | `platform::open` | |
| `apps/featherplay/src/pages/settings.rs`, `apps/featherplay/src/top_bar.rs` | Title bar recolour, copy the API token, clipboard state | Already go through `native`; they call `platform` instead | |
| `apps/featherplay/src/pages/sign_in/webview.rs` | WebView2 on its own COM thread | `platform::webview` | The page's strings and the cookie check (`session.rs`) |
| `apps/featherplay/src/pages/sign_in/frame.rs` | The sign-in frame window; its Win32 subclass | Subclass: `platform::webview` | The Slint frame |
| `apps/featherplay/src/pages/sign_in/browser/known.rs`, `apps/featherplay/src/pages/sign_in/browser/launch.rs` | Finding Edge, Chrome, Brave and Vivaldi (registry, file associations); starting one with the DevTools pipe in a kill-on-close job | `platform::browsers` | `browser.rs`, `cdp.rs`, `profile.rs`, `session.rs`: no Win32 there, apart from a test helper in `browser.rs` |
| `apps/featherplay/src/updates/install.rs` | Install location from the uninstall key; starting the setup outside the job | `platform::installer` | Download and signature checks |
| `apps/featherplay/src/fonts.rs` | Fallback families by Windows name; letting go of the fonts nothing draws with 30 s after the window hides (`let_go`) | The family list: `platform::fonts` | The fontique registration and its file cache (it uses `i_slint_core`), the renderer's typefaces (`release_fonts`) |
| `apps/featherplay/src/perf.rs` | Process times, system queries, heap walks, window messages | Moves too (decision 3) | |
| `crates/integrations/src/tray.rs`, `crates/integrations/src/tray_menu.rs`, `crates/integrations/src/icons.rs`, `crates/integrations/build.rs` | Tray icon, hover text, the themed menu, the icon drawings | `platform::tray` | |
| `crates/integrations/src/smtc.rs` | Media controls through souvlaki | `platform::media_controls` | |
| `crates/integrations/src/taskbar.rs` | Thumb buttons, taskbar theme | `platform::taskbar` | |
| `crates/integrations/src/notify.rs` | WinRT toasts | `platform::notify` | |
| `crates/integrations/src/hotkeys.rs` | Global hotkeys (global-hotkey) | Stays in integrations (decision 4) | |
| `crates/store/src/secrets.rs` | Credential Manager store, `Local` persistence, 2,560-byte chunks | The store backend and its limits: `platform::credentials` | Keys, chunking, error redaction |
| `crates/proxy/src/winhttp.rs` | WinHTTP proxy lookup | `platform::proxy` | The `System` trait and lookups in `crates/proxy` |
| `crates/audio/src/priority.rs` | MMCSS "Pro Audio", decoder and scan priority | `platform::thread` | |
| `crates/audio/src/tmp.rs`, `crates/audio/src/download.rs` | Is a temp file in use; positioned reads and writes | `platform::files` | |
| `crates/audio/src/dsp/cost.rs`, `crates/audio/src/stream_tests.rs` (tests only) | Thread CPU time | `platform::thread` (a test helper) | |
| `crates/streams/src/sidecars.rs` | No console window for helpers | `platform::process` | The pins (decision 5) |
| `crates/streams/src/native.rs` | Kill-on-close job for the preprocessor | `platform::process` | |
| `crates/streams/src/js.rs` | A private Windows heap for each QuickJS run | `platform::heap` (create, alloc, free, destroy) | The rquickjs `Allocator` impl |
| `apps/featherplay/tests/app/support.rs`, `apps/featherplay/tests/app/memory.rs`, `apps/featherplay/tests/app/smoothness.rs` | Hand-declared kernel32 calls | `platform::thread` and `platform::memory` | |

**What stays in `crates/integrations`.** Discord (`crates/integrations/src/discord.rs`),
SponsorBlock (`crates/integrations/src/sponsorblock.rs`) and the local API with Amuse
(`crates/integrations/src/local_api/`). These are services, not OS
features. `UiCommand` and `NowPlaying` stay there too. The platform crate can't use them,
because it sits below integrations. So the tray, the media controls and the thumb buttons
report their own small events (play/pause, next, previous, show, quit, a menu choice). The
app maps those to `UiCommand`, as `shell.rs` already does for the tray's events.

**Done when:**

- Outside `crates/platform/src/windows/` and `vendor/`, nothing names `windows::`,
  `webview2_com` or a Win32 type.
- The Linux check job passes with stubs.
- Tests, snapshots, exe size and perf timings match the baseline.

### Phase 3: a controller crate

**Done**, in two steps (3a and 3b, at the end of this section). The plan as it was:

A new crate, `crates/controller` (`featherplay-controller`), holds the app's logic that
doesn't need a window. It must not depend on Slint, winit or `windows`. The app crate keeps
pages, the UI bridge, windows and startup.

**What moves**, about 14,500 of the app crate's 44,000 lines:

| Module | Notes |
|---|---|
| `apps/featherplay/src/controller.rs` and all of `apps/featherplay/src/controller/` (`account`, `local_api`, `notice`, `queue`, `reconnect`, `silences`, `song_versions`, `streams`) | The loop, its actions and effects, stream preparation and resolves ahead |
| `apps/featherplay/src/scrobbler.rs` | Last.fm and ListenBrainz |
| `apps/featherplay/src/presence.rs` | Discord presence and its thread |
| `apps/featherplay/src/catalog.rs` | The data source the UI and controller share |
| `apps/featherplay/src/link.rs` | Link parsing. `search_page`, which returns a UI `Page`, stays in the app. |
| `apps/featherplay/src/updates.rs` (the check: `Release`, `Stamp`, `Remote`, `Status`, `help`, the runner's network part) and `apps/featherplay/src/updates/install.rs` (download and verify) | The triggers and the banner and toast (`arm`, `page_settled`, `maybe_run`, `show`, `restart`, the snapshot helpers) stay in the app. |
| `apps/featherplay/src/suggest.rs` (`Suggester`, `Next`, `Pick`, `pick_of`) | The pacing and cache of search suggestions. The Slint models and timer stay. |
| `apps/featherplay/src/diagnostics.rs` and `apps/featherplay/src/diagnostics/` | Moves too (decision 6) |

**What must be cut.** These are the ties those modules have today to the app, Slint or Win32.
Files in this table are under `apps/featherplay/src/`.

| Tie | Where | Plan |
|---|---|---|
| `crate::app::spawn_detached`, `crate::app::blocking_detached` | `controller.rs`, most of `controller/`, `scrobbler.rs`, `updates.rs` | Plain tokio helpers. They move to the controller crate and the app imports them. |
| `crate::pages::sign_in::sweep_browser_profiles` | `controller.rs` (startup) | The app calls it before starting the controller. Or it moves with `browser/profile.rs`, which has no UI. |
| `crate::router::Page` | `controller/queue.rs` (`PlayingFrom::page`), `link.rs` | A plain enum in the controller crate (album, playlist, artist and so on), which the app maps to `Page`. `Page::kind` returns a Slint type, so `Page` can't move as it is. |
| `crate::perf::fixtures`, `crate::perf::fixture_stream` | `controller.rs`, `controller/streams.rs` | A field in `Options`, set by the app when the harness runs |
| `crate::diagnostics::*` (`helpers_failed`, `resolve_failed`, `set_tool_versions`, `report`, `sign_in_kept`) | `controller.rs`, `controller/account.rs` | Move with diagnostics (decision 6) |
| `crate::fixtures::Fixtures` | `catalog.rs` (`Source::Fixtures`) | Moves with the catalog (decision 7) |
| `crate::updates` (`Help`, `Release`, `help`) | `controller.rs`, `controller/notice.rs` | Move with the update check |
| `windows::` in `open_url` | `controller/account.rs` | Gone after phase 2 (`platform::open`) |
| `slint::invoke_from_event_loop` | `updates.rs` (`changed_elsewhere`) | A callback the app gives the update runner |
| The `log!` macro | everywhere | The `log` crate's macros, which already reach the log file through `Facade`, or a `log!` exported by the controller crate |

**Built: step 3a, the lower layer.** `crates/controller` exists, with no Slint, winit or
`windows` in its tree (`windows` comes only through `featherplay-platform`'s Windows
dependencies). In it so far: `task` (`spawn_detached`, `blocking_detached`; the app reaches
them as `crate::task`), `diagnostics` with `uptime` and the `log!` macro (the app takes it in
with `#[macro_use]` and re-exports `diagnostics`), `link` (`search_page` stays in the app's
`link.rs`), `suggest` (the Slint rows and the timer stay in the app's `suggest.rs`), and
`updates` with `install` (the app's `updates.rs` keeps the triggers, toasts, "Restart to
update" and the snapshot states, re-exports the check, and gives the runs their redraw of
About through `updates::on_change`). The plain enum is `place::Place` (`Album`, `Playlist`,
`Artist`, `History`), which the app turns into its `Page` (`From<Place> for Page`); search
suggestions' picks use it now, and `PlayingFrom::page` can take it when the queue moves. The
offline update tests and their fixtures are in `crates/controller/tests/`; the release keys
stay in `apps/featherplay/keys/`, where the signing scripts read them.

**Built: step 3b, the controller.** On top of 3a: `controller` (the loop and all of
`controller/`), `scrobbler`, `presence`, `catalog` and `fixtures`, with the demo set's files
(`crates/controller/fixtures/demo`). The ties were cut this way:

- `PlayingFrom::page` is a `Place`; the Up next panel maps it to a `Page` to open it.
- The app sweeps the browser sign-in's leftover profiles (`sweep_browser_profiles`) just
  before it starts the controller's thread, instead of the controller during its start.
- The performance harness sets `Options::fixture_stream` (its local file for every song;
  set, the controller reads no account, fetches no helpers and resolves nothing) and
  lengthens the fixtures' lists through `Fixtures::lengthened_by`. The controller crate has
  no harness feature; a build without the harness leaves both unset.
- The `dev-cookies-file` feature is the controller crate's too; the app's turns it on.
- The Last.fm keys and the Discord client ID are still `option_env!` at compile time, now
  in the controller crate: cargo gives every crate the same environment.

The app keeps the name `crate::controller` for the interface (a re-export, as every page
imports from it) and reaches the rest of the crate by its own name
(`featherplay_controller::catalog`, `::diagnostics`, `::task` and so on). Scrobbling's and
presence's internals are the crate's own; only `build_keys` and Discord's `Status` are
public. The controller's tests, and the queue tests that need no window (`playing_from`,
`song_menu_queue`), run in `cargo nextest run -p featherplay-controller`.

The numbers: the app crate's `src/` went from 39,841 lines before phase 3 to 26,218 (35,525
after 3a); the controller crate has 13,857 lines in `src/` and 15,035 with its tests.

**The interface.** `UiLink` (`crates/controller/src/controller.rs`):

- **In:** `Action` (the window) and `UiCommand` (integrations and the local API), each on an
  unbounded channel; `Options` at start.
- **Out:** one `Fn(UiEvent) + Send` callback. `UiEvent::Player(PlayerState)` is the state,
  and the other variants are notices (account changes, toasts, errors, the update banner,
  Discord and local API status, silence marks). The app's callback posts them to the event
  loop. A test's callback can collect them.
- **Shared:** the `Catalog`.

**Done when:**

- The controller's tests run without creating a window.
- The app crate has lost roughly a third of its Rust.

### Phase 4: smaller files

**Done.** Each file in the table below is now a parent file plus a folder of the same name
(`native.rs` and `native/`), split along the lines proposed, with its tests beside the code
they test or in a `tests.rs` of their own. Code moved verbatim; public paths stay the same
through re-exports, so no caller changed. Where the split went further than proposed:
`ytm/src/api/http.rs` (the HTTP client) and `controller/src/updates/stamp.rs` (the check's
stamp), each to bring its parent under 1,000 lines. `parts.slint`, `settings.slint`,
`home.slint` and `content.slint` re-export what moved out of them, so no `import` changed.

**Over 1,000 lines now** (counted on main, the tests inside a file included). The test
files and `player.rs` stay on purpose; the others passed 1,000 after phase 4, and the last
column gives the split that would help:

| File | Lines | Why, or the split that would help |
|---|---|---|
| `apps/featherplay/src/follow/backdrop.rs` | 1,963 | The field blur/tone maths apart from row-bank baking, worker pool and tests |
| `apps/featherplay/src/covers.rs` | 1,944 | The disk cache and decode pipeline apart from the GPU/memory eviction and tests |
| `apps/featherplay/src/pages/settings/search.rs` | 1,892 | `table()`, the settings' row table, to `search/table.rs`, and the tests to `search/tests.rs` |
| `crates/proxy/src/lib.rs` | 1,732 | Custom proxy validation/redaction and tests apart from client building |
| `apps/featherplay/src/lyrics.rs` | 1,697 | View updates, word-timing and instrumental-break state apart from tests |
| `crates/core/src/player.rs` | 1,696 | One state machine reads best in one place (decision 9) |
| `crates/streams/src/native/request.rs` | 1,692 | Request building, direct JSON parser and property tests |
| `crates/ytm/tests/it/convert.rs` | 1,624 | Test file (decision 8) |
| `crates/streams/src/chain/tests.rs` | 1,561 | Test file (decision 8): `chain.rs`'s tests, moved out whole |
| `apps/featherplay/ui/bottom_bar.slint` | 1,556 | The volume's pieces (`VolumeSlider`, `VolumeRow`, `VolumeButton`, `VolumeLayer`) and the speed's (`SpeedPill`, `SpeedLayer`) to files of their own |
| `apps/featherplay/src/snapshot.rs` | 1,543 | The tests' offscreen `Scene` apart from the `--snapshot` command (`run`, `render`); `snapshot/table.rs` already holds the page list |
| `apps/featherplay/ui/pages/now_playing.slint` | 1,524 | The side-by-side layout and lyrics header apart from the cover and wash pieces |
| `crates/core/tests/it/player.rs` | 1,501 | Test file (decision 8) |
| `apps/featherplay/ui/pages/lyrics.slint` | 1,496 | Line/word rendering and glow/depth layers apart from the full-view header and menus |
| `apps/featherplay/ui/app.slint` | 1,481 | Main window shell, overlays and dialogs |
| `apps/featherplay/src/app.rs` | 1,472 | `Ctx` and its load helpers apart from `run`, `run_window` and `on_event`; not an obvious line |
| `crates/platform/src/windows/window.rs` | 1,439 | The tests to `window/tests.rs` |
| `apps/featherplay/src/lyrics/lookup.rs` | 1,410 | The provider race and fallback logic apart from its tests |
| `apps/featherplay/src/follow.rs` | 1,333 | The tests to `follow/tests.rs` |
| `crates/streams/src/chain.rs` | 1,277 | Ad-gate, bot-check and client-retry state apart from `Chain::run` |
| `apps/featherplay/ui/pages/home/hero.slint` | 1,262 | Hero card apart from the band field and narrow-width layout |
| `apps/featherplay/ui/pages/settings/rows.slint` | 1,229 | `Segmented`, `Switch`, `Field` and `Dropdown` controls apart from row wrappers |
| `apps/featherplay/src/sidebar.rs` | 1,229 | Persistence records (`recent`, `played`, `hidden`, `pinned`) apart from UI syncing and tests |
| `apps/featherplay/src/pages/stats.rs` | 1,195 | Formatting/chart builders apart from page callbacks and tests |
| `apps/featherplay/src/pages/content.rs` | 1,188 | Track-list model updates and cover release apart from tests |
| `apps/featherplay/src/pages/settings.rs` | 1,188 | Section bindings apart from shell/page wiring |
| `crates/store/tests/it/store.rs` | 1,172 | Test file (decision 8); its per-key tests are two tables now |
| `apps/featherplay/src/quick_search.rs` | 1,162 | The tests can move out to `quick_search/tests.rs` |
| `crates/streams/src/js.rs` | 1,128 | Bytecode cache and QuickJS runner apart from tests |
| `crates/streams/src/native.rs` | 1,123 | The resolver's health/cache helpers apart from request building and tests |
| `apps/featherplay/ui/pages/home.slint` | 1,119 | Shortcuts grid apart from the shelves |
| `crates/ytm/src/api.rs` | 1,102 | Raw InnerTube query types apart from `YtMusic` methods |
| `crates/controller/src/updates/install.rs` | 1,034 | The tests to `updates/install/tests.rs` |
| `crates/store/src/settings.rs` | 1,020 | Barely over; setting enums and lenient deserialisation can split if it grows |
| `crates/audio/src/voice/source.rs` | 1,012 | Barely over; tests can move out if it grows |
| `crates/controller/src/presence.rs` | 1,006 | Discord presence formatting and custom app ID handling apart from tests |
| `crates/controller/src/scrobbler.rs` | 1,000 | Barely over; Last.fm and ListenBrainz workers can split if it grows |

**Duplicates** (`cargo tree -d`, normal dependencies, Windows x64, checked for 0.4.1). The
workspace's unused `symphonia = "=0.6.1"` entry is gone (the audio crate pins 0.5.5, rodio's
version). Every other duplicate comes from a crate we don't own, and none can go with a
lock-file change alone. The newest copies are `windows-sys` 0.61, `itertools` 0.15 and
`syn` 3 (Slint's compiler, at build time), `hashbrown` 0.17 (fontique, parley, indexmap) and
`miniz_oxide` 0.9 (flate2). `muda` 0.19 and `keyboard-types` 0.7 went on 2026-11-20: Slint's winit backend takes
tray-icon's muda 0.21 (vendored then, upstream since Slint 1.19). The older
ones:

| Older copy | Pulled in by | To remove it |
|---|---|---|
| `windows` 0.44 | souvlaki 0.8.3 | Gone in phase 5: souvlaki 0.9.3, on `windows` 0.62 like the rest |
| `windows-sys` 0.59 | global-hotkey 0.10 (the latest, as 0.9 was) | upstream |
| `windows-sys` 0.52 | winit 0.30, glutin | upstream |
| `getrandom` 0.2 | uuid 0.8 in discord-rich-presence 1.1.0 (the latest) | upstream |
| `bitflags` 1 | symphonia-core 0.5 | upstream |
| `itertools` 0.14 | ytmapi-rs 0.3.3 | upstream |
| `hashbrown` 0.14, 0.16 | rowan, clru (Slint) | upstream |
| `smol_str` 0.2, `syn` 2 | winit; proc macros (build time) | upstream |
| `miniz_oxide` 0.8 | png 0.18 (image, tiny-skia) | upstream |

Phase 5 took souvlaki 0.9.3 for the Windows media card: the same SMTC calls on `windows`
0.62, so `windows` 0.44 left the tree. It stays Windows only: its MPRIS backends poll every
10 ms, so Linux serves MPRIS itself over zbus (`platform::media_controls`). global-hotkey went
to 0.10 in phase 5 for its X11 key fixes; 0.10 still pulls `windows-sys` 0.59.

The plan as it was:

These source files were over 1,000 lines. The count leaves out `vendor/`, `spikes/`,
`target/` and the test folders, and includes the tests inside `src/` files. Where a file's
tests start late, the code part is smaller than the total.

| File | Lines (code before tests) | Proposed split |
|---|---|---|
| `apps/featherplay/ui/pages/settings.slint` | 2,849 | One component per section (playback, sound, lyrics, scrobbling, Discord, local API, window, account) in `ui/pages/settings/`; the shared rows and dialogs in their own file |
| `crates/streams/src/native.rs` | 2,766 (1,570) | `native/` with the resolver and its health; the embed page and `state.json`; request bodies and the answer's parsing; the players' cache and the preprocessing child |
| `crates/ytm/src/convert.rs` | 2,681 (2,620) | One file per section it already has: lyrics, search, playlists and library, album and artist, radio, account, Home, Explore, history |
| `crates/streams/src/chain.rs` | 1,910 (817) | The code is under 1,000. Move the tests to `chain/tests.rs`. |
| `apps/featherplay/src/pages/settings.rs` | 1,818 (1,595) | One module per section, matching the Slint split |
| `apps/featherplay/src/perf.rs` | 1,784 | Moves too (decision 3) |
| `crates/controller/src/controller/streams.rs` | 1,776 (1,093) | The resolve-ahead queue (hints, page slots) apart from the saved streams; tests beside each |
| `apps/featherplay/src/pages/home.rs` | 1,693 (1,155) | The feed and its paging and disk cache; the hero and its wash; the shelf layout (`arrange`) |
| `crates/ytm/src/api.rs` | 1,674 (1,311) | The `YtMusic` methods apart from the raw query types and the guest token |
| `crates/audio/src/voice.rs` | 1,627 (1,144) | The ring and its seqlock; the decoder thread; `RingSource` and its gains |
| `crates/controller/src/controller.rs` | 1,596 | The interface types (`Action`, `UiEvent`, `PlayerState`, `UiLink`); startup; effects; messages |
| `crates/audio/src/stream_tests.rs` | 1,552 (all tests) | By area: start, seek, crossfade, devices |
| `apps/featherplay/src/updates.rs` | 1,521 (1,414) | Splits in phase 3 (check versus UI) |
| `apps/featherplay/ui/parts.slint` | 1,517 | Rows, cards, covers, buttons and text styles in separate files |
| `crates/core/src/player.rs` | 1,386 | Stays (decision 9) |
| `crates/controller/src/controller/account.rs` | 1,354 (1,044) | Sign-in and identity apart from settings changes |
| `apps/featherplay/src/snapshot.rs` | 1,297 | The page table apart from the offscreen run |
| `crates/streams/src/ytdlp.rs` | 1,285 (747) | Under 1,000 without its tests: tests to their own file |
| `apps/featherplay/src/lyrics.rs` | 1,285 (1,006) | Fetching and caching apart from the view |
| `crates/audio/src/engine.rs` | 1,226 (1,174) | The public `AudioEngine` handle apart from the engine thread |
| `apps/featherplay/src/pages/sign_in/webview.rs` | 1,215 (886) | Moves to the platform crate in phase 2; tests to their own file |
| `apps/featherplay/src/pages/sign_in/browser.rs` | 1,212 (574) | Tests to their own file |
| `apps/featherplay/src/native.rs` | 1,164 | Splits as it moves into `platform::window` and `platform::clipboard` |
| `crates/streams/src/sidecars.rs` | 1,152 (820) | Tests to their own file |
| `apps/featherplay/ui/pages/home.slint` | 1,121 | The hero apart from the shelves |
| `apps/featherplay/ui/pages/content.slint` | 1,022 | Look again after the other splits |
| `apps/featherplay/src/covers.rs` | 1,021 (913) | Under 1,000 without its tests |

Three integration test files are over 1,000 lines too: `crates/core/tests/it/player.rs`,
`crates/ytm/tests/it/convert.rs` and `crates/store/tests/it/store.rs`. They can split by
area into modules of the same test program (decision 8: they stay).

**The perf harness.** `apps/featherplay/src/perf.rs` builds only with the `perf-harness`
feature. It reaches into the app from several places in `apps/featherplay/src/` (`app.rs`,
`covers.rs`, `suggest.rs`, `busy.rs`, `fixtures.rs`, `native.rs`, `controller.rs`,
`controller/streams.rs`). The plan
is a `perf/` module folder behind the same feature: the script runner, the measurements, and
the hooks. Its Win32 calls move to the platform crate.

**Duplicates.** Run `cargo tree -d` and remove duplicate dependency versions where that's
safe. The lock file has two versions of `windows`, for example. Any file left over 1,000
lines gets listed here, with the reason.

### Decisions for these phases

These were open questions in the first draft. Each has a default now; say so if one should change.

1. **Translations in the platform crate.** It depends on `featherplay-core` and uses `tr!`.
   Core is pure logic with serde only, so this keeps the plumbing small.
2. **The window handle type.** `platform::window::Handle`, a small `Copy` type each OS
   module defines: on Windows it holds the HWND, on Linux the X11 window id or the Wayland
   surface. It's built in one place, `Handle::from_raw` from Slint's `raw-window-handle`,
   which the app's `shell::handle` (and `shell::when_handle`, for windows made later) calls;
   a raw handle of another kind gives none. Outside the platform crate it's opaque but for
   `Debug`, which prints the HWND in hex as the log has always shown it. Every window
   function, the media controls, the thumb buttons, the sign-in page's frame and the window
   in front (`window::Foreground`) take or give it; the Windows module unwraps it to an
   `HWND` inside.
3. **The perf harness's Win32 calls** (and the hand-declared kernel32 calls in
   `apps/featherplay/tests/app/`) move to the platform crate, behind a `perf` feature where
   only the harness needs them. No named exceptions to "nothing outside platform names Win32".
4. **Hotkeys** stay in `crates/integrations`: `global-hotkey` is cross-platform and the file
   has no Win32 code. A Wayland portal version, if it ever comes, goes in the platform crate.
5. **Helper pins** stay in `crates/streams/src/sidecars.rs`, one table per
   `cfg(target_os, target_arch)`, because two workflows and the site's build read that file.
   Only the process handling moves.
6. **Diagnostics** (the log, the report, redaction) move into the controller crate. The app
   already depends on it, so `log!` stays usable everywhere above it.
7. **Fixtures** move with the catalog into the controller crate. The perf harness's hooks in
   them become a callback the app sets, so the controller crate never sees the harness.
8. **Long test files** stay as they are. They don't affect how the app reads.
9. **`crates/core/src/player.rs`** stays one file: one state machine reads best in one place.
10. **Unsupported reporting.** One `Feature` enum and `platform::supports(Feature)`, so every
    platform's gaps are listed in one place.
