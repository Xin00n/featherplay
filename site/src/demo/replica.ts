// Binds every `[data-replica]` on the page to the one shared player store, and the desktop
// around it (the taskbar button, the tray icon and its hover text) to the same state.

import { songs, type Song } from "../data/songs";
import {
  albumLine,
  createPlayer,
  formatTime,
  isNowView,
  lineNow,
  lyricsSource,
  type Player,
  type PlayerState,
  type QueueTab,
  type View,
} from "./player";
import { setGlow } from "./glow";
import { runLine } from "./lines";
import { followLyrics } from "./follow";
import { bindAudio } from "./audio";
import { bindCredits } from "./credit";
import { rendered } from "./bind-pieces";
import { lineItems, markLines } from "./lyric-lines";

let shared: Player | null = null;

// The toast: one timer for the page (every player shows the same toast; resting the pointer
// on any of them holds it), and one live region that's always there, so it's announced
// once (a region that appears with its text often isn't read at all).
let toastTimer = 0;
let toastHeld = false;
function armToast(player: Player) {
  clearTimeout(toastTimer);
  if (!toastHeld) toastTimer = window.setTimeout(() => player.dismissToast(), 5000);
}
function holdToast(held: boolean, player: Player) {
  toastHeld = held;
  if (held) clearTimeout(toastTimer);
  else armToast(player);
}
let toastLive: HTMLElement | null = null;
function liveRegion(): HTMLElement {
  if (toastLive) return toastLive;
  toastLive = document.createElement("p");
  toastLive.className = "visually-hidden";
  toastLive.setAttribute("role", "status");
  toastLive.dataset.toastLive = "";
  document.body.append(toastLive);
  return toastLive;
}

/** The page's one player. The first replica's rendered state is where it starts. */
export function sharedPlayer(initial?: Parameters<typeof createPlayer>[1]["initial"]): Player {
  shared ??= createPlayer(songs, { initial });
  return shared;
}

const $ = <T extends Element = HTMLElement>(root: ParentNode, sel: string) => root.querySelector<T>(sel);
const $$ = <T extends Element = HTMLElement>(root: ParentNode, sel: string) => [...root.querySelectorAll<T>(sel)];

function setAll(root: ParentNode, sel: string, fn: (el: HTMLElement) => void) {
  for (const el of $$(root, sel)) fn(el);
}

const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The song's lines, and under them where they come from (as the app's lyrics view ends). */
function linesWithSource(song: Song): HTMLLIElement[] {
  const items = lineItems(song, { className: "line" });
  if (!items.length) return [];
  const source = document.createElement("li");
  source.className = "source";
  source.textContent = lyricsSource(song);
  return [...items, source];
}

/** A song row as the app's SongRow draws it, cloned from the Up next list's own markup. */
function songRow(template: HTMLElement | null, song: Song, current: boolean, playing: boolean): HTMLElement {
  const row = (template?.cloneNode(true) as HTMLElement | undefined) ?? document.createElement("button");
  row.dataset.play = song.id;
  row.dataset.row = song.id;
  row.removeAttribute("aria-label");
  if (current) row.setAttribute("aria-current", "true");
  else row.removeAttribute("aria-current");
  // Its own verb, not the template's: the current song's row pauses it while it plays.
  const verb = row.querySelector("[data-row-verb]");
  if (verb) verb.textContent = current && playing ? "Pause " : "Play ";
  const img = row.querySelector("img");
  if (img) {
    img.src = song.cover;
    img.loading = "eager";
  }
  const t = row.querySelector(".t");
  const a = row.querySelector(".a");
  const d = row.querySelector(".dur");
  if (t) t.textContent = song.title;
  if (a) a.textContent = song.artist;
  if (d) d.textContent = formatTime(song.durationMs);
  return row;
}

/**
 * Moves `el` from where it was (`from`) to where it is now, as one eased motion (FLIP).
 * The window is drawn scaled (the laptop's screen, Make it yours), so the distances measured
 * on screen are turned back into the element's own pixels before they're applied; otherwise
 * it would start part way and jump.
 */
function glideFrom(el: HTMLElement, from: DOMRect, duration: number) {
  const to = el.getBoundingClientRect();
  const frame = el.closest<HTMLElement>("[data-replica]") ?? el;
  if (!to.width || !from.width || !frame.offsetWidth || reduced()) return;
  // Screen pixels per pixel of the window (measured on the window, never on `el`, which may
  // still be mid-glide from a quick second toggle).
  const k = frame.getBoundingClientRect().width / frame.offsetWidth;
  const sx = from.width / to.width;
  const dx = (from.left - to.left) / k;
  const dy = (from.top - to.top) / k;
  if (Math.abs(dx) < 1 && Math.abs(dy) < 1 && Math.abs(sx - 1) < 0.01) return;
  el.animate(
    [
      { transformOrigin: "0 0", transform: `translate(${dx}px, ${dy}px) scale(${sx})` },
      { transformOrigin: "0 0", transform: "none" },
    ],
    { duration, easing: "cubic-bezier(0.77, 0, 0.175, 1)" },
  );
}

function bindReplica(root: HTMLElement, player: Player) {
  // Inert until now (Replica.astro): without script it is a still of the app, not a hundred
  // controls that do nothing.
  root.inert = false;
  // On the page's desktop (Window.astro) the caption buttons act on the window: minimise to
  // the tray, maximise and restore, close (which asks, as the app does). Elsewhere the three are
  // only drawn: the title bar's window buttons, with nothing to press.
  const inWindow = !!root.closest("[data-window]");
  if (!inWindow) {
    for (const el of $$<HTMLButtonElement>(root, '[data-act="minimise"], [data-act="maximise"], [data-act="close"]')) {
      el.disabled = true;
      el.setAttribute("aria-hidden", "true");
      el.tabIndex = -1;
    }
  }
  const windowAct = (act: string) => root.dispatchEvent(new CustomEvent("fp-window", { bubbles: true, detail: act }));
  // Up next as a sheet over the page, where the window is too narrow for it beside the page
  // (app.slint panel-fit, 952 px: the end of replica.css); the bar's button opens and closes it.
  const narrow = () => root.clientWidth > 0 && root.clientWidth < 952;
  const setSheet = (open: boolean) => {
    if (open) root.dataset.sheet = "true";
    else delete root.dataset.sheet;
    setAll(root, '[data-act="queue"]', (el) => el.setAttribute("aria-pressed", String(open)));
  };
  // The sidebar's toggle (sidebar_toggle.slint) folds the sidebar to its icon rail and back, the
  // page gliding with its edge while data-side-slide is set (replica.css); at once with reduced
  // motion. Under wide-min (1100 px), where the rail is the window's, it opens the full sidebar
  // over the page instead (data-side-over), which a page picked or a click elsewhere closes.
  const forcedRail = () => root.clientWidth > 0 && root.clientWidth < 1100;
  let slideEnd = 0;
  const slide = () => {
    clearTimeout(slideEnd);
    if (reduced()) delete root.dataset.sideSlide;
    else {
      root.dataset.sideSlide = "";
      slideEnd = window.setTimeout(() => delete root.dataset.sideSlide, 320);
    }
  };
  const labelToggle = () => {
    const folded = forcedRail() ? root.dataset.sideOver !== "true" : root.dataset.rail === "true";
    setAll(root, '[data-act="sidebar"]', (el) => el.setAttribute("aria-label", folded ? "Expand sidebar" : "Collapse sidebar"));
  };
  const toggleSidebar = () => {
    slide();
    if (forcedRail()) root.dataset.sideOver = String(root.dataset.sideOver !== "true");
    else root.dataset.rail = String(root.dataset.rail !== "true");
    labelToggle();
  };
  const closeOver = () => {
    if (root.dataset.sideOver !== "true") return;
    slide();
    delete root.dataset.sideOver;
    labelToggle();
  };
  if ("ResizeObserver" in window) {
    new ResizeObserver(() => {
      if (!forcedRail()) delete root.dataset.sideOver;
      labelToggle();
    }).observe(root);
  }
  const lines = $<HTMLOListElement>(root, "[data-lines]")!;
  // The side panel's Lyrics tab: the same lines on a card, following the song on their own.
  const sideLines = $<HTMLOListElement>(root, "[data-side-lines]");
  const sidePanel = $(root, "[data-side-lyrics]");
  const seek = $<HTMLInputElement>(root, "[data-seek]")!;
  const seekLine = $(root, "[data-seek-line]");
  const seekTip = $(root, "[data-seek-tip]");
  const thumb = $(root, "[data-thumb]");
  // Out of view (the stage scrolled away, Make it yours not reached yet), nothing in it runs:
  // its progress lines wait in place and its playing mark holds still (app-controls.css),
  // starting from where the song is when it comes back. Off screen, the browser may tick
  // them on the page's own thread.
  if ("IntersectionObserver" in window) {
    const io = new IntersectionObserver(
      (es) => {
        // The latest answer (a busy moment can deliver two in one call).
        const e = es[es.length - 1];
        if (e.isIntersecting === !root.hasAttribute("data-away")) return;
        root.toggleAttribute("data-away", !e.isIntersecting);
        last.run = "";
        // Back in view: its lines are marked and placed again where the song is.
        if (e.isIntersecting) {
          last.line = undefined;
          instant = true;
        }
        render(player.state);
      },
      { rootMargin: "64px" },
    );
    io.observe(root);
    // Its section waited to be laid out (src/scripts/release.ts): asked again once it is.
    const ask = () => {
      io.unobserve(root);
      io.observe(root);
    };
    document.addEventListener("released", (e) => (e as CustomEvent<Element>).detail.contains(root) && ask());
    root.closest("main > section")?.addEventListener("contentvisibilityautostatechange", (e) => !(e as Event & { skipped: boolean }).skipped && ask());
  }
  for (const type of ["pointerenter", "pointerleave", "focusin", "focusout"])
    seekLine?.addEventListener(type, () => {
      last.run = "";
      render(player.state);
    });
  if (thumb?.parentElement && "ResizeObserver" in window) {
    let lineW = -1;
    new ResizeObserver(([e]) => {
      const w = Math.round(e.contentRect.width);
      if (lineW >= 0 && w !== lineW) {
        last.run = "";
        render(player.state);
      }
      lineW = w;
    }).observe(thumb.parentElement);
  }
  const searchInput = $<HTMLInputElement>(root, "[data-search-input]");
  const volume = $<HTMLInputElement>(root, "[data-volume]");
  const volumeWrap = $(root, "[data-volume-wrap]");
  const rowTemplate = $(root, ".queue [data-row]");
  const toast = $(root, "[data-toast]");
  const toastText = $(root, "[data-toast-text]");
  const npCover = $(root, ".np-cover");
  const npText = $(root, ".np-text");
  // Home's card's title: 40 px on one line where that holds it, else 32 px on up to two
  // (hero.slint). Measured as the song changes on Home and as the card's width changes (the
  // page shown, the window resized, Up next opened).
  const bandTitle = $(root, "[data-resume-title]");
  const fitTitle = () => {
    if (!bandTitle?.clientWidth) return;
    delete bandTitle.dataset.fit;
    if (bandTitle.scrollWidth > bandTitle.clientWidth) bandTitle.dataset.fit = "m";
  };
  if (bandTitle && "ResizeObserver" in window) {
    let titleW = -1;
    new ResizeObserver(([e]) => {
      const w = Math.round(e.contentRect.width);
      if (w !== titleW) {
        titleW = w;
        fitTitle();
      }
    }).observe(bandTitle);
  }

  let last: {
    view?: View;
    song?: string | null;
    playing?: boolean;
    second?: number;
    line?: number;
    minimised?: boolean;
    lyricsOn?: boolean;
    theme?: string;
    query?: string;
    result?: string | null;
    liked?: boolean;
    shuffle?: boolean;
    repeat?: string;
    volume?: number;
    muted?: boolean;
    lyricsKey?: string;
    queueOpen?: boolean;
    sideOpen?: boolean;
    tabs?: string;
    queue?: string;
    sideShown?: boolean;
    sideOnNow?: boolean;
    sideLine?: number;
    history?: string;
    likedList?: string;
    toast?: number | null;
    run?: string;
    next?: string;
  } = {};

  // The lines follow the song; the wheel or a finger over them moves them for a while.
  const lyricsPanel = $(root, "[data-lyrics]");
  const follower = lyricsPanel ? followLyrics(lyricsPanel, lines) : null;
  const sideFollower = sidePanel && sideLines ? followLyrics(sidePanel, sideLines) : null;
  // The window resized (the page's desktop lays the app out for its size): the lines wrap
  // anew, so the one being sung is placed again at once, as the app's do.
  if (lyricsPanel && "ResizeObserver" in window) {
    let seen = "";
    new ResizeObserver(() => {
      const size = `${lyricsPanel.clientWidth}x${lyricsPanel.clientHeight}`;
      if (!lyricsPanel.clientWidth || size === seen) return;
      seen = size;
      const song = player.state.song;
      if (!song) return;
      const i = lineNow(player.state);
      follower?.follow(i >= 0 ? ((lines.children[i] as HTMLElement | undefined) ?? null) : null, true);
      last.sideShown = false;
    }).observe(lyricsPanel);
  }

  // --- What the visitor does ---------------------------------------------------------
  root.addEventListener("click", (e) => {
    const target = (e.target as Element).closest<HTMLElement>("[data-play], [data-act], [data-page], [data-tab], [data-chip], .line");
    if (!(e.target as Element).closest('.sidebar, [data-act="sidebar"]')) closeOver();
    if (!target || !root.contains(target)) return;
    // A click on a control with a tooltip hides the tooltip until the pointer leaves.
    const tipped = target.closest<HTMLElement>(".fp-tipped");
    // One listener however often it is pressed (a key repeats and never leaves).
    if (tipped && !tipped.hasAttribute("data-dismissed")) {
      tipped.dataset.dismissed = "";
      tipped.addEventListener("pointerleave", () => delete tipped.dataset.dismissed, { once: true });
    }
    if (target.matches(".line")) {
      follower?.release();
      sideFollower?.release();
      player.seek(Number(target.dataset.at));
      return;
    }
    if (target.dataset.page) {
      closeOver();
      player.show(target.dataset.page as View);
      return;
    }
    if (target.dataset.tab) {
      player.setQueueTab(target.dataset.tab as QueueTab);
      return;
    }
    if (target.dataset.chip) {
      const i = target.dataset.chip;
      setAll(root, "[data-chip]", (c) => c.setAttribute("aria-selected", String(c.dataset.chip === i)));
      setAll(root, "[data-chip-list]", (l) => (l.hidden = l.dataset.chipList !== i));
      return;
    }
    if (target.dataset.play) {
      // The current song's row toggles it, as the app's cover play button does.
      if (player.state.song?.id === target.dataset.play && target.matches(".row")) player.toggle();
      else player.play(target.dataset.play);
      return;
    }
    const s = player.state;
    switch (target.dataset.act) {
      case "home":
        player.show("home");
        break;
      case "back":
        player.back();
        break;
      case "sidebar":
        toggleSidebar();
        break;
      case "nowplaying":
        if (isNowView(s.view)) player.back();
        else player.show("now");
        break;
      case "toggle":
        player.toggle();
        break;
      case "previous":
        player.previous();
        break;
      case "next":
        player.next();
        break;
      case "notforme":
        player.notForMe();
        break;
      case "undo":
        player.undo();
        break;
      case "lyrics":
        // No lyrics for this song: a press says so under the song (the app's Lyrics tab).
        if (s.song && s.song.lyrics.length === 0) {
          if (!isNowView(s.view)) player.show("now");
          setAll(root, "[data-no-lyrics]", (el) => (el.textContent = el.textContent ? "" : "No lyrics for this song"));
        } else player.show(s.view === "lyrics" ? "now" : "lyrics");
        break;
      case "queue":
        // A narrow window: the sheet, over whatever page is open.
        if (narrow()) {
          const open = root.dataset.sheet !== "true";
          if (open) {
            if (isNowView(s.view)) player.toggleSide(true);
            else player.toggleQueue(true);
          }
          setSheet(open);
          break;
        }
        // On Now playing it hides and shows the side panel; over a page, Up next.
        if (isNowView(s.view)) player.toggleSide();
        else player.toggleQueue();
        break;
      case "maximise":
      case "close":
        windowAct(target.dataset.act);
        break;
      case "source":
        // "Playing from" (and Home's card's source): the demo's songs are a list of its own,
        // so it opens Up next.
        player.setQueueTab("next");
        if (isNowView(s.view)) player.toggleSide(true);
        else player.toggleQueue(true);
        break;
      case "clear":
        // Up next's Clear: dimmed and inert with nothing after the song playing.
        if (target.getAttribute("aria-disabled") !== "true") player.clearQueue();
        break;
      case "minimise":
        player.minimise();
        break;
      case "shuffle":
        player.toggleShuffle();
        break;
      case "repeat":
        player.cycleRepeat();
        break;
      case "like": {
        const wasLiked = !!s.song && s.liked.includes(s.song.id);
        player.toggleLike();
        // The heart pops when a like is added: the glyph at 0.8, back to 1 over t-fast.
        if (!wasLiked && !reduced()) {
          for (const svg of $$<SVGElement>(root, ".like svg")) {
            svg.animate([{ transform: "scale(0.8)" }, { transform: "scale(1)" }], {
              duration: 140,
              easing: "cubic-bezier(0.23, 1, 0.32, 1)",
            });
          }
        }
        break;
      }
      case "mute":
        // At zero, the button brings the sound back; otherwise it mutes and unmutes.
        if (s.volume === 0) player.setVolume(0.7);
        else player.toggleMute();
        break;
    }
  });

  $(root, "[data-search]")?.addEventListener("submit", (e) => {
    e.preventDefault();
    if (searchInput) player.search(searchInput.value);
  });
  // A pasted link (or anything pasted) searches at once, as the app does.
  searchInput?.addEventListener("paste", () => setTimeout(() => player.search(searchInput.value), 0));

  seek.addEventListener("input", () => player.seek(Number(seek.value)));
  // The time under the pointer, above the seek line.
  seekLine?.addEventListener("pointermove", (e) => {
    const song = player.state.song;
    if (!song || !seekTip) return;
    const r = seekLine.getBoundingClientRect();
    const f = Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    seekTip.textContent = formatTime(f * song.durationMs);
    const w = seekTip.offsetWidth;
    const local = f * seekLine.offsetWidth;
    seekTip.style.transform = `translateX(${Math.round(local - w / 2)}px)`;
  });

  volume?.addEventListener("input", () => player.setVolume(Number(volume.value) / 100));
  // The wheel over the slider: 5 % a notch, as the app's.
  volumeWrap?.addEventListener(
    "wheel",
    (e) => {
      if (!e.deltaY) return;
      e.preventDefault();
      const notch = e.deltaMode === 1 ? e.deltaY / 3 : e.deltaY / 100;
      player.setVolume(player.state.volume - notch * 0.05);
    },
    { passive: false },
  );

  // The toast leaves after a few seconds, unless the pointer rests on it.
  toast?.addEventListener("pointerenter", () => holdToast(true, player));
  toast?.addEventListener("pointerleave", () => holdToast(false, player));

  // --- Drawing the state ----------------------------------------------------------------
  const keepFocus = (fallback: string) => {
    const active = document.activeElement as HTMLElement | null;
    if (active && root.contains(active) && active.offsetParent === null) $(root, fallback)?.focus();
  };

  let instant = true; // the first placement doesn't glide in
  function glide(index: number) {
    const li = index >= 0 ? (lines.children[index] as HTMLElement | undefined) : undefined;
    follower?.follow(li ?? null, instant);
    instant = false;
  }

  const fill = (list: HTMLElement | null, ids: string[], current: string | null) => {
    if (!list) return;
    list.replaceChildren(
      ...ids
        .map((id) => songs.find((s) => s.id === id))
        .filter((s): s is Song => !!s)
        .map((s) => songRow(rowTemplate, s, s.id === current, player.state.playing)),
    );
  };

  /** The one view this window keeps (data-pin-view), if it keeps one. */
  const pinned = (root.dataset.pinView as View | undefined) || null;
  function render(s: PlayerState) {
    // A window held to one view (the download card's, on the cover) shows that, whatever the
    // page's player is on.
    const view = pinned ?? s.view;
    const song = s.song;
    const songChanged = (song?.id ?? null) !== last.song;

    if (view !== last.view) {
      // The lyrics toggle glides the cover and its words to their other place (t-lyrics,
      // ease-in-out), while the panel and the lines fade (replica.css).
      const toggling = isNowView(view) && last.view !== undefined && isNowView(last.view);
      const fromCover = toggling && npCover ? npCover.getBoundingClientRect() : null;
      const fromText = toggling && npText ? npText.getBoundingClientRect() : null;

      root.dataset.view = view;
      const browse = !isNowView(view);
      setAll(root, '[data-chrome="browse"]', (el) => (el.hidden = !browse));
      for (const pane of $$(root, "[data-pane]")) {
        const name = pane.dataset.pane;
        pane.hidden = name === "now" ? browse : name !== view;
      }
      setAll(root, "[data-page]", (el) =>
        el.dataset.page === view && !el.hasAttribute("data-liked-link")
          ? el.setAttribute("aria-current", "page")
          : el.removeAttribute("aria-current"),
      );
      keepFocus(browse ? ".side-item" : ".back");
      last.line = undefined; // re-glide once the lines are laid out again
      last.queueOpen = undefined;

      if (fromCover && npCover) glideFrom(npCover, fromCover, 300);
      if (fromText && npText) glideFrom(npText, fromText, 300);
    }

    // The lyrics toggles: pressed while the lyrics show. A song without lyrics keeps the cover
    // view and the toggles say "No lyrics", never pressed; the note under the song is only for
    // a press on them, and goes with the song.
    const hasLyrics = !!song && song.lyrics.length > 0;
    const lyricsKey = `${view}|${hasLyrics}`;
    if (lyricsKey !== last.lyricsKey) {
      const showing = view === "lyrics" && hasLyrics;
      setAll(root, "[data-lyrics-toggle]", (el) => el.setAttribute("aria-pressed", String(showing)));
      setAll(root, "[data-lyrics-tip]", (el) => (el.textContent = !hasLyrics ? "No lyrics" : showing ? "Hide lyrics" : "Lyrics"));
      last.lyricsKey = lyricsKey;
    }
    if (songChanged) setAll(root, "[data-no-lyrics]", (el) => (el.textContent = ""));

    if (s.lyricsOn !== last.lyricsOn) root.dataset.lyricsOn = String(s.lyricsOn);

    // The app's own theme ("Make it yours"): until one is picked, the window follows the page.
    const theme = s.themeSet ? s.theme : "";
    if (theme !== last.theme) {
      if (theme) root.dataset.theme = theme;
      else delete root.dataset.theme;
      last.theme = theme;
    }

    // The song's colour restyles the whole window: an unseen one takes it when it comes back
    // into view (render runs again then), not with every song change.
    if (song && !root.hasAttribute("data-away") && root.style.getPropertyValue("--song") !== song.colour) root.style.setProperty("--song", song.colour);
    if (songChanged && song) {
      root.dataset.song = song.id;
      root.dataset.hasLyrics = String(song.lyrics.length > 0);
      for (const img of $$<HTMLImageElement>(root, "[data-bar-cover], [data-np-cover], [data-resume-cover]")) {
        img.src = song.cover;
      }
      setAll(root, "[data-bar-title], [data-np-title], [data-resume-title]", (el) => (el.textContent = song.title));
      // "album · year" under the artist; no line for a track without an album.
      setAll(root, "[data-np-album]", (el) => {
        el.textContent = albumLine(song);
        el.hidden = !song.album;
      });
      setAll(root, "[data-bar-artist], [data-np-artist], [data-resume-artist]", (el) => (el.textContent = song.artist));
      setAll(root, "[data-band-album]", (el) => (el.textContent = song.album ? ` · ${albumLine(song)}` : ""));
      if (view === "home") fitTitle();
      setAll(root, "[data-bar-duration]", (el) => (el.textContent = formatTime(song.durationMs)));
      setAll(root, "[data-similar]", (el) => (el.textContent = `Similar to ${song.title}`));
      setAll(root, "[data-row]", (el) =>
        el.dataset.row === song.id ? el.setAttribute("aria-current", "true") : el.removeAttribute("aria-current"),
      );
      fill($(root, "[data-related-list]"), player.related().map((r) => r.id), song.id);
      seek.max = String(song.durationMs);
      lines.replaceChildren(...linesWithSource(song));
      sideLines?.replaceChildren(...linesWithSource(song));
      sideFollower?.release();
      last.sideShown = false; // placed at once on the new lines once they show
      follower?.release();
      // Back to the top for the new lines, then the first placement on them is instant (set
      // after, as glide() spends it).
      glide(-1);
      instant = true;
      last.line = undefined;
      last.second = undefined;
      last.liked = undefined;
      setGlow(song.colour);
    }

    // Home's card: "Next" and the song after this one in the queue, or no line at its end.
    const nextKey = `${song?.id}|${s.queueEnd}`;
    if (nextKey !== last.next) {
      const at = song ? songs.findIndex((x) => x.id === song.id) : -1;
      const after = at >= 0 && at + 1 < s.queueEnd ? songs[at + 1] : null;
      setAll(root, "[data-band-next]", (el) => (el.hidden = !after));
      if (after) {
        for (const img of $$<HTMLImageElement>(root, "[data-band-next-cover]")) img.src = after.cover;
        setAll(root, "[data-band-next-title]", (el) => (el.textContent = after.title));
        setAll(root, "[data-band-next-artist]", (el) => (el.textContent = ` · ${after.artist}`));
      }
      last.next = nextKey;
    }

    if (s.playing !== last.playing || songChanged) {
      // The current row's button pauses it while it plays (as the app's cover button).
      for (const verb of $$(root, "[data-row-verb]")) {
        const row = verb.closest<HTMLElement>("[data-row]");
        verb.textContent = row?.dataset.row === song?.id && s.playing ? "Pause " : "Play ";
      }
    }
    if (s.playing !== last.playing) {
      root.dataset.playing = String(s.playing);
      setAll(root, "[data-play-label]", (el) => el.setAttribute("aria-label", s.playing ? "Pause" : "Play"));
      setAll(root, "[data-play-text]", (el) => (el.textContent = s.playing ? "Pause" : "Play"));
      last.second = undefined;
    }

    if (song) {
      // The progress (the bar's line and its thumb) runs on the
      // compositor: one linear animation from here to the song's end, started again only when
      // the song, play, the place or the page shown changes. Nothing is restyled or laid out
      // per frame, and a line that isn't rendered (a page not shown) waits for its page.
      const run = `${song.id}|${s.playing}|${s.jumps}|${s.retimes}|${view}`;
      if (run !== last.run) {
        const fraction = Math.min(1, s.positionMs / song.durationMs);
        const left = Math.max(0, song.durationMs - s.positionMs);
        // Restarted on the next frame with every other line, reads before writes (lines.ts).
        const run = s.playing && !root.hasAttribute("data-away");
        setAll(root, "[data-progress]", (el) => runLine({ el, prop: "transform", ends: () => [`scaleX(${fraction})`, "scaleX(1)"], ms: left, run }));
        // The thumb shows only while the line is pointed at or focused, and runs only then: an
        // unseen element's animation isn't given to the compositor, and would restyle the page
        // every frame. In pixels of its line; the line changing width, or the pointer coming
        // or going, starts it again (below).
        if (thumb) {
          const ends = (): [string, string] => {
            const w = thumb.parentElement?.clientWidth ?? 0;
            return [`${(fraction * w).toFixed(2)}px 0`, `${w}px 0`];
          };
          // Pointed at or focused: it runs; otherwise it only takes its place.
          runLine({ el: thumb, prop: "translate", ends, ms: left, run: run && !!seekLine?.matches(":hover, :focus-within") });
        }
        last.run = run;
      }
      const second = Math.floor(s.positionMs / 1000);
      if (second !== last.second) {
        const at = formatTime(s.positionMs);
        setAll(root, "[data-bar-time]", (el) => (el.textContent = at));
        seek.value = String(s.positionMs);
        seek.setAttribute("aria-valuetext", `${at} of ${formatTime(song.durationMs)}`);
        last.second = second;
      }
      const line = lineNow(s);
      // Out of view the lines wait (each mark is a colour fade, each glide a move).
      if (line !== last.line && !root.hasAttribute("data-away")) {
        for (const list of sideLines ? [lines, sideLines] : [lines]) markLines(list, ".line", line);
        if (view === "lyrics") glide(line);
        last.line = line;
      }
      const liked = s.liked.includes(song.id);
      if (liked !== last.liked) {
        setAll(root, '[data-act="like"]', (el) => {
          el.setAttribute("aria-pressed", String(liked));
          el.setAttribute("aria-label", liked ? "Remove like" : "Like");
        });
        last.liked = liked;
      }
    }

    if (s.shuffle !== last.shuffle) {
      setAll(root, '[data-act="shuffle"]', (el) => el.setAttribute("aria-pressed", String(s.shuffle)));
      last.shuffle = s.shuffle;
    }
    if (s.repeat !== last.repeat) {
      setAll(root, '[data-act="repeat"]', (el) => {
        el.dataset.repeat = s.repeat;
        el.setAttribute("aria-pressed", String(s.repeat !== "off"));
        el.setAttribute("aria-label", s.repeat === "one" ? "Repeat one" : s.repeat === "all" ? "Repeat all" : "Repeat off");
      });
      last.repeat = s.repeat;
    }

    if (s.volume !== last.volume || s.muted !== last.muted) {
      const silent = s.muted || s.volume === 0;
      root.dataset.muted = String(silent);
      volumeWrap?.style.setProperty("--vol", String(s.volume));
      if (volume && Number(volume.value) !== Math.round(s.volume * 100)) volume.value = String(Math.round(s.volume * 100));
      volume?.setAttribute("aria-valuetext", silent ? "Muted" : `${Math.round(s.volume * 100)} %`);
      setAll(root, '[data-act="mute"]', (el) => el.setAttribute("aria-label", silent ? "Unmute" : "Mute"));
      last.volume = s.volume;
      last.muted = s.muted;
    }

    if (s.queueOpen !== last.queueOpen || s.sideOpen !== last.sideOpen) {
      root.dataset.queueOpen = String(s.queueOpen);
      root.dataset.sideOpen = String(s.sideOpen);
      const shown = isNowView(view) ? s.sideOpen : s.queueOpen;
      setAll(root, "[data-queue]", (el) => (el.hidden = !shown));
      setAll(root, '[data-act="queue"]', (el) => el.setAttribute("aria-pressed", String(shown)));
      last.queueOpen = s.queueOpen;
      last.sideOpen = s.sideOpen;
    }
    // The tabs: while the full lyrics view shows the lines (or with lyrics off) the Lyrics tab
    // steps aside and Up next takes its place; the visitor's tab comes back after, as the app's.
    const lyricsTab = s.lyricsOn && !(view === "lyrics" && hasLyrics);
    const tab: QueueTab = s.queueTab === "lyrics" && !lyricsTab ? "next" : s.queueTab;
    const tabs = `${tab}|${lyricsTab}`;
    if (tabs !== last.tabs) {
      // The tab count changing resizes the pill: it jumps to its place rather than glide
      // there from where the old width put it.
      const pill = $(root, ".tab-pill");
      const recount = last.tabs !== undefined && last.tabs.endsWith(String(!lyricsTab));
      if (pill && recount) pill.style.transition = "none";
      root.dataset.queueTab = tab;
      root.dataset.lyricsTab = String(lyricsTab);
      if (pill && recount) {
        void pill.offsetWidth;
        pill.style.transition = "";
      }
      setAll(root, "[data-tab]", (el) => {
        el.setAttribute("aria-selected", String(el.dataset.tab === tab));
        if (el.dataset.tab === "lyrics") el.hidden = !lyricsTab;
      });
      setAll(root, "[data-tab-panel]", (el) => (el.hidden = el.dataset.tabPanel !== tab));
      keepFocus(".queue [data-tab='next']");
      last.tabs = tabs;
    }

    // Up next: the song playing, pinned, then the songs after it in the queue; Clear drops
    // those, and then there's nothing up next.
    const at = song ? songs.findIndex((x) => x.id === song.id) : -1;
    const queue = `${at}|${s.queueEnd}`;
    if (queue !== last.queue) {
      setAll(root, '[data-tab-panel="next"] [data-row]', (row) => {
        const i = songs.findIndex((x) => x.id === row.dataset.row);
        const li = row.closest("li");
        if (li) li.hidden = i < at || i >= s.queueEnd;
      });
      const none = at + 1 >= s.queueEnd;
      setAll(root, "[data-up-empty]", (el) => (el.hidden = !none));
      setAll(root, '[data-act="clear"]', (el) => el.setAttribute("aria-disabled", String(none)));
      keepFocus('[data-act="clear"]');
      last.queue = queue;
    }

    // The Lyrics tab's lines follow the song while they're on screen; placed at once when the
    // tab opens (hidden, they have no layout to follow by).
    // The panel is narrower over a page than beside Now playing, so the lines re-wrap there:
    // a move between the two places them again too.
    const onNow = isNowView(view);
    const sideShown = !!sideFollower && hasLyrics && tab === "lyrics" && !s.minimised && (onNow ? s.sideOpen : s.queueOpen);
    if (sideShown && song && sideLines) {
      const line = lineNow(s);
      const fresh = !last.sideShown || onNow !== last.sideOnNow;
      if (fresh || line !== last.sideLine) {
        const li = line >= 0 ? (sideLines.children[line] as HTMLElement | undefined) : undefined;
        sideFollower!.follow(li ?? null, fresh);
        last.sideLine = line;
      }
    }
    last.sideShown = sideShown;
    last.sideOnNow = onNow;

    const history = s.history.join();
    if (history !== last.history) {
      fill($(root, "[data-history-list]"), s.history, song?.id ?? null);
      last.history = history;
    }
    const likedList = s.liked.join() + "|" + (song?.id ?? "");
    if (likedList !== last.likedList) {
      fill($(root, "[data-liked-list]"), s.liked, song?.id ?? null);
      setAll(root, "[data-liked-empty]", (el) => (el.hidden = s.liked.length > 0));
      last.likedList = likedList;
    }

    if ((s.toast?.id ?? null) !== last.toast) {
      if (toast && toastText) {
        toast.hidden = !s.toast;
        if (s.toast) toastText.textContent = s.toast.text;
      }
      last.toast = s.toast?.id ?? null;
    }

    if (view === "search" && (s.query !== last.query || (s.result?.id ?? null) !== last.result)) {
      const box = $(root, "[data-search-result]");
      const empty = $(root, "[data-search-empty]");
      box?.replaceChildren(...(s.result ? [songRow(rowTemplate, s.result, s.result.id === song?.id, s.playing)] : []));
      if (empty) empty.hidden = !!s.result || !s.query;
      if (searchInput && searchInput.value !== s.query) searchInput.value = s.query;
      last.query = s.query;
      last.result = s.result?.id ?? null;
    }

    last.view = view;
    last.song = song?.id ?? null;
    last.playing = s.playing;
    last.minimised = s.minimised;
    last.lyricsOn = s.lyricsOn;
  }

  // Its first drawing (a window wired late, as it comes near) catches up with the player at
  // once: no line fading to its colour, nothing easing on a clock of its own.
  root.classList.add("theme-quiet");
  player.subscribe(render);
  requestAnimationFrame(() => requestAnimationFrame(() => root.classList.remove("theme-quiet")));
}

let bound = false;

export function bindReplicas(): Player | null {
  const roots = $$<HTMLElement>(document, "[data-replica]");
  if (!roots.length) return null;
  const first = roots[0];
  const player = sharedPlayer({
    songId: first.dataset.song,
    positionMs: Number(first.dataset.at ?? 0),
    view: (first.dataset.view as View) ?? "home",
    playing: false,
  });
  if (bound) return player;
  bound = true;
  // The hero's window is wired at once; the others (Make it yours, the features' picture)
  // when they come within a screen of the viewport or, failing that, one per idle moment,
  // so the first screen's start-up doesn't pay for windows nobody can see yet. Until then
  // they show the server's frame of the same state, and on binding they catch up with the
  // shared player (subscribe renders the current state at once).
  const wired = new WeakSet<Element>();
  const wire = (root: HTMLElement) => {
    if (wired.has(root)) return;
    wired.add(root);
    near?.unobserve(root);
    bindReplica(root, player);
  };
  const [hero, ...rest] = roots;
  const near =
    rest.length && "IntersectionObserver" in window
      ? new IntersectionObserver(
          (entries) => {
            for (const e of entries) if (e.isIntersecting) wire(e.target as HTMLElement);
          },
          { rootMargin: "100% 0px" },
        )
      : null;
  wire(hero);
  for (const root of rest) {
    if (near) near.observe(root);
    else wire(root);
  }
  const idle = (fn: () => void) =>
    "requestIdleCallback" in window ? requestIdleCallback(fn, { timeout: 4000 }) : setTimeout(fn, 1500);
  const queue = near ? [...rest] : [];
  const step = () => {
    const root = queue.shift();
    if (root) wire(root);
    if (queue.length) idle(step);
    else near?.disconnect();
  };
  if (queue.length) idle(step);
  const live = liveRegion();
  let toastId: number | null = null;
  player.subscribe((s) => {
    const id = s.toast?.id ?? null;
    if (id === toastId) return;
    toastId = id;
    live.textContent = s.toast?.text ?? "";
    if (s.toast) armToast(player);
    else {
      // Gone (Undo, or its time): a pointer that rested on it can't leave it any more.
      clearTimeout(toastTimer);
      toastHeld = false;
    }
  });
  bindAudio(player);
  bindCredits(player);
  return player;
}
