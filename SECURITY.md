# Security

## Reporting a vulnerability

Please report security problems privately, not in a public issue. On GitHub, open the
repository's **Security** tab and choose **Report a vulnerability**, or go straight to
<https://github.com/candygoogy/featherplay/security/advisories/new>. Only you and the
maintainer can see the report.

Say which version you used (Settings > Account > About featherplay), what you did and what
happened, and how to reproduce it if you can. Leave out your own cookies, sessions and tokens;
a made-up or expired value shows the problem just as well.

I'll reply in the report. A fix ships in a new release, and the advisory is published with
it.

## What's in scope

- The app, `featherplay.exe` (on Linux the AppImage and the binary in the `.tar.gz`), and the
  code in this repository.
- Credential storage. featherplay keeps your YouTube Music session, your Last.fm session
  (and your own Last.fm API key, if you set one), your ListenBrainz token and the local API's
  token in Windows Credential Manager, or on Linux in the Secret Service (your desktop's
  keyring). A way to read them from outside your account, or to make featherplay write them
  somewhere else (a file, a log, a request to the wrong host), is in scope.
- What some features keep on your PC, and send nowhere: the lyrics' timing and the lyrics
  you picked, per song (`lyrics.json` in the settings folder: video ids and LRCLIB's words,
  nothing about your account); the listening history for the Stats page
  (`stats/plays-YYYY-MM.jsonl` in the settings folder); the quick search's last five picks
  (`quick-search.json` in the cache folder); the desktop lyrics' place on screen, any custom
  Discord app ID, and any custom proxy URL (in `settings.toml`; proxy credentials, if you
  enter them, are redacted from logs, passed to yt-dlp through environment variables rather
  than command-line arguments, and withheld from browser and WebView2 sign-in flags); and,
  with **Start when you sign in** on, the entry the
  system runs at sign-in (the `featherplay` value under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, or
  `~/.config/autostart/dev.candygoogy.featherplay.desktop`), which starts the exe or AppImage
  it was turned on in with `--autostart`. A way to make any of them leave your PC, or to make
  that entry start something other than featherplay, is in scope.
- Where the YouTube Music session goes. featherplay sends it only to YouTube Music,
  itself, never to yt-dlp, and writes it to no file. Songs' streams are looked up without
  it; only a song YouTube restricts by age (`signed_step` in `crates/streams/src/chain.rs`),
  or a lookup that hits YouTube's bot check on a VPN or proxy (`bot_check_step`, remembered
  for 30 minutes on that route and cleared when the proxy or DNS setting changes), is looked
  up once more as the signed-in account.
  A way to make the session reach anyone else, or go with any other lookup, is in scope.
- The browser sign-in's temporary profile. "Use Microsoft Edge" (or Google Chrome, Brave or
  Vivaldi; on Linux Chromium and Firefox too) runs that browser with a new profile in
  `%LOCALAPPDATA%\featherplay\signin-*` (Linux: `~/.cache/featherplay/signin-*`, or for a Snap
  or Flatpak browser `featherplay-signin-*` in `~/snap/<name>/common` or
  `~/.var/app/<app id>/cache`), keeps only the YouTube Music session from it and deletes the
  folder afterwards; a start deletes any that a crash left behind
  (`apps/featherplay/src/pages/sign_in/browser/profile.rs`). The browser first runs plainly,
  with no pipe and no switch about automation, for you to sign in and close (featherplay
  closes it after 15 minutes). On Windows it then runs headless on the profile, on a blank
  page, where featherplay asks it for the cookies over the pipe and closes it; no web page is
  open while the pipe is (`apps/featherplay/src/pages/sign_in/browser.rs`). On Linux
  featherplay reads the profile's cookie database itself
  (`crates/platform/src/linux/browsers/cookies.rs`): Chromium's values are encrypted with the
  fixed key of its basic store (`--password-store=basic`), and one encrypted with the
  desktop's keyring is refused, never decrypted. A way to make it keep more than that
  session, outlive the sign-in, read another profile than its own, or have the pipe open
  while a page is, is in scope.
- The local listeners, both off by default and on 127.0.0.1 only. The local API (port 26538)
  answers only requests that carry its token, name the loopback address as their host, and
  don't come from a web page (`crates/integrations/src/local_api/gate.rs`). The Amuse
  endpoint (port 9863) has no token, as Pear Desktop's Amuse plugin has none: it only says
  what's playing, and any app on the PC can read that while it's on. It checks the `Host` the
  same way, and of web pages it answers only the Amuse widget's origin, `https://6klabs.com`,
  matched exactly; any other `Origin` gets a 403 with no CORS headers
  (`crates/integrations/src/local_api/amuse.rs`). Reaching either from another PC, reading
  the Amuse endpoint from any other web page, controlling playback through it, or using the
  local API without its token is in scope.
- The helpers. featherplay downloads yt-dlp and Deno on the first run and checks each file
  against a SHA256 hash pinned in its code (`crates/streams/src/sidecars.rs`), then lets
  yt-dlp update itself. A way to get featherplay to run a file that wasn't checked is in scope.
- Automatic updates. The installed copy downloads a newer release's setup only from the
  project's GitHub releases, over HTTPS, and only if the release's `SHA256SUMS.txt` carries
  a minisign signature (`SHA256SUMS.txt.minisig`) by one of the two public keys built into
  featherplay (`apps/featherplay/keys/`), with the trusted comment `featherplay vX.Y.Z` for
  that release. Then the setup must match its SHA256 in that file, and the version must be
  newer than the one running. The private keys never reach GitHub: the maintainer signs
  each release by hand on their own PC. A missing, invalid or mismatched signature means no
  download, and About says the update couldn't be verified; there's no fallback to an
  unsigned file (`crates/controller/src/updates/install.rs`). A way to make featherplay
  install a file that's unsigned, signed for another release, or doesn't match its
  checksum, or an older version, is in scope. Versions up to 0.1.2 check only the SHA256.
- The installer and uninstaller (`packaging/windows/`), including what the uninstaller
  deletes (the start entry above among it) and which processes it closes.

Out of scope:

- Problems in YouTube Music, Google sign-in, WebView2, yt-dlp or Deno themselves. Report
  those to their projects.
- Programs that already run as your user. They can read Credential Manager entries or the
  keyring like any saved password, as well as `settings.toml`, and featherplay can't
  prevent it.
- The Last.fm API key and secret built into the release. Any desktop Last.fm client has to
  ship its pair inside the program, where anyone can extract it, so they aren't secret. The
  pair belongs to an API account used only by featherplay and can be rotated. If you'd
  rather use your own, set it in Settings > Scrobbling > API settings.

## Supported versions

Only the latest release gets security fixes. If you run an older version, update to the
latest one first.
