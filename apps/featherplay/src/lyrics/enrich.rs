//! The Translation and Romanization buttons: their session cache, network work and the
//! decoration model handed to Slint. Google is asked only while a button is on.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::Duration;

use featherplay_core::model::TrackId;
use featherplay_lyrics::enrich::{self as service, Batch, Client};
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::app::Ctx;
use crate::pages::settings;
use crate::ui::{LyricDecoration, LyricsData};

/// Non-blank lines to translate before deciding whether the song already matches the target.
const FIRST_CHUNK: usize = 8;
const MAX_CACHED: usize = 64;
const FEED_ROWS: usize = 4;
const FEED_EVERY: Duration = Duration::from_millis(4);

/// A song's lines and what was found for each of them: `None` for a line not asked for yet.
#[derive(Clone, Debug, Default)]
struct Cached {
    source: Vec<String>,
    generation: u64,
    answers: HashMap<Kind, Vec<Option<String>>>,
}

impl Cached {
    /// Reuse answers for unchanged words when another lyrics source replaces this one.
    fn new(source: Vec<String>, generation: u64, old: Option<&Cached>) -> Self {
        let mut cached = Self {
            source,
            generation,
            answers: HashMap::new(),
        };
        if let Some(old) = old {
            for (&kind, answers) in &old.answers {
                let mut known = HashMap::new();
                for (line, answer) in old.source.iter().zip(answers) {
                    if let Some(text) = answer {
                        known.entry(same_text(line)).or_insert(text.as_str());
                    }
                }
                let entries = cached
                    .source
                    .iter()
                    .map(|line| {
                        known
                            .get(&same_text(line))
                            .map(|&text| text.to_owned())
                            .or_else(|| kind.initial(line))
                    })
                    .collect();
                cached.answers.insert(kind, entries);
            }
        }
        cached
    }

    fn pending(&mut self, kind: Kind) -> Option<Vec<String>> {
        let answers = self
            .answers
            .entry(kind)
            .or_insert_with(|| self.source.iter().map(|line| kind.initial(line)).collect());
        to_ask(&self.source, answers)
    }

    fn answered(&self) -> bool {
        self.answers.iter().any(|(&kind, answers)| {
            self.source
                .iter()
                .zip(answers)
                .any(|(line, answer)| answer.is_some() && kind.needs_answer(line))
        })
    }
}

/// A line's text as lines are matched across a swap: without spaces, in lower case.
fn same_text(line: &str) -> String {
    line.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// What to send for the lines with nothing `found` yet: those lines, the others blank (so
/// not sent). `None` when every line has its answer.
fn to_ask(source: &[String], found: &[Option<String>]) -> Option<Vec<String>> {
    found.iter().any(Option::is_none).then(|| {
        source
            .iter()
            .zip(found)
            .map(|(line, found)| match found {
                None => line.clone(),
                Some(_) => String::new(),
            })
            .collect()
    })
}

/// `batch`'s answers into the lines that had none; those already found stay.
fn merge(found: &mut [Option<String>], batch: Batch) {
    for (slot, answer) in found.iter_mut().zip(batch.lines) {
        if slot.is_none() {
            *slot = Some(answer.unwrap_or_default());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    /// Into a language: "en" or a bundled app language's code
    /// (`settings::lyrics_translation_target`).
    Translation(&'static str),
    Romanization,
}

impl Kind {
    fn needs_answer(self, line: &str) -> bool {
        match self {
            Self::Translation(_) => !line.trim().is_empty(),
            Self::Romanization => service::has_non_latin(line),
        }
    }

    fn initial(self, line: &str) -> Option<String> {
        (!self.needs_answer(line)).then(String::new)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Job {
    id: TrackId,
    generation: u64,
    kind: Kind,
}

/// The lines showing: their song and generation. Their text is the song's `Cached::source`.
#[derive(Clone, Debug)]
struct Current {
    id: TrackId,
    generation: u64,
}

#[derive(Default)]
struct State {
    live: bool,
    current: Option<Current>,
    cache: HashMap<TrackId, Cached>,
    jobs: HashSet<Job>,
    generation: u64,
}

impl Current {
    fn job(&self, kind: Kind) -> Job {
        Job {
            id: self.id.clone(),
            generation: self.generation,
            kind,
        }
    }
}

impl State {
    fn begin(&mut self, current: &Current, kind: Kind, enabled: bool) -> Option<Vec<String>> {
        let job = current.job(kind);
        if !self.live || !enabled || self.jobs.contains(&job) {
            return None;
        }
        let lines = self.cache.get_mut(&current.id)?.pending(kind)?;
        self.jobs.insert(job);
        Some(lines)
    }

    fn finish(&mut self, job: Job, result: Result<Batch, String>) -> Option<String> {
        self.jobs.remove(&job);
        let cached = self.cache.get_mut(&job.id)?;
        if cached.generation != job.generation {
            return None;
        }
        let answers = cached.answers.get_mut(&job.kind)?;
        match result {
            Ok(batch) => {
                merge(answers, batch);
                None
            }
            Err(error) => Some(error),
        }
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    /// Hands a returned song's decorations to every lyrics view a few lines per frame, as
    /// the source lines themselves are fed in `lyrics.rs`.
    static FEED: Timer = Timer::default();
}

struct Answer {
    current: Current,
    target: &'static str,
    translation: Option<Result<Batch, String>>,
    romanization: Option<Result<Batch, String>>,
}

pub(super) fn init(ctx: &Rc<Ctx>, data: &LyricsData) {
    let c = ctx.clone();
    data.on_set_translation(move |on| set_translation(&c, on));
    let c = ctx.clone();
    data.on_pick_translation_target(move |index| {
        if settings::pick_lyrics_translation_target(&c, index) {
            target_changed(&c);
        }
    });
    // Following the app, the target moves with its language; the list's names are
    // translated too.
    let weak = Rc::downgrade(ctx);
    crate::language::on_change(move || {
        if let Some(c) = weak.upgrade() {
            settings::show_translation_targets(&c);
            target_changed(&c);
        }
    });
    let c = ctx.clone();
    data.on_set_romanization(move |on| set_romanization(&c, on));
}

pub(super) fn live_changed(ctx: &Rc<Ctx>, live: bool) {
    STATE.with(|state| state.borrow_mut().live = live);
    if live {
        if let Some(ui) = ctx.window() {
            show_cached(&ui.global::<LyricsData>(), false);
        }
        request(ctx);
        crate::mini::lyrics_changed(ctx);
    }
}

/// The language Translate uses may have changed (picked in Settings, or the app's while
/// following it): every row shows that language's lines at once, rows queued for a later
/// frame in the old one too, and what is missing is asked for.
fn target_changed(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LyricsData>();
    show_cached(&data, true);
    refresh_loading(&data);
    if data.get_translation_on() {
        request_decorations(ctx, false);
    }
    crate::mini::lyrics_changed(ctx);
}

fn set_translation(ctx: &Rc<Ctx>, on: bool) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LyricsData>();
    data.set_translation_on(on);
    settings::set_lyrics_translation(ctx, on);
    if on {
        show_cached(&data, false);
        request(ctx);
    } else {
        refresh_loading(&data);
    }
    crate::mini::lyrics_changed(ctx);
}

fn set_romanization(ctx: &Rc<Ctx>, on: bool) {
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LyricsData>();
    data.set_romanization_on(on);
    settings::set_lyrics_romanization(ctx, on);
    if on {
        show_cached(&data, false);
        request(ctx);
    } else {
        refresh_loading(&data);
    }
    crate::mini::lyrics_changed(ctx);
}

/// Another song or another set of words for this song came to the view.
pub(super) fn lines_changed(ctx: &Rc<Ctx>, data: &LyricsData, id: &TrackId, source: Vec<String>) {
    let has_non_latin = source.iter().any(|line| service::has_non_latin(line));
    // Other lines for the song showing (better ones swapped in, or chosen): they come at once,
    // with what is kept for them, so no line loses its added text for a moment.
    let swapped = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let swapped = state
            .current
            .as_ref()
            .is_some_and(|current| current.id == *id);
        let old = state.cache.remove(id);
        let kept = old.as_ref().is_some_and(|c| c.source == source);
        // The current song's entry is always there, with the lines it was made with.
        if !(swapped && kept) {
            state.generation = state.generation.wrapping_add(1);
            let generation = state.generation;
            state.current = Some(Current {
                id: id.clone(),
                generation,
            });
        }
        // Lines whose text stays keep what was found for them.
        let cached = match old {
            Some(mut cached) if kept => {
                cached.generation = state.generation;
                cached
            }
            old => Cached::new(source, state.generation, old.as_ref()),
        };
        // Songs shown with Translate and Romanize off, as by default, kept a copy of their
        // lines each, up to `MAX_CACHED` (2026-12-04).
        state.cache.retain(|_, c| c.answered());
        if state.cache.len() >= MAX_CACHED {
            state.cache.clear();
        }
        state.cache.insert(id.clone(), cached);
        swapped
    });
    data.set_has_non_latin(has_non_latin);
    show_cached(data, swapped);
    request(ctx);
}

/// A track with no lines is showing, or the view is between tracks.
pub(super) fn clear(data: &LyricsData) {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.current = None;
    });
    FEED.with(Timer::stop);
    data.set_decorations(ModelRc::new(VecModel::default()));
    data.set_has_non_latin(false);
    data.set_has_translation(false);
    data.set_translation_needless(false);
    data.set_has_romanization(false);
    data.set_translation_loading(false);
    data.set_romanization_loading(false);
}

fn request(ctx: &Rc<Ctx>) {
    request_decorations(ctx, true);
}

fn request_decorations(ctx: &Rc<Ctx>, include_romanization: bool) {
    // Fixture and snapshot runs are self-contained: never turn a saved switch into an
    // external request from a test or a design render.
    if ctx.catalog.fixtures().is_some() {
        return;
    }
    let Some(ui) = ctx.window() else { return };
    let data = ui.global::<LyricsData>();
    let translation_on = data.get_translation_on();
    let romanization_on =
        include_romanization && data.get_romanization_on() && data.get_has_non_latin();
    let target = settings::lyrics_translation_target();
    let Some((current, translation, romanization)) = STATE.with(|state| {
        let mut state = state.borrow_mut();
        if !state.live {
            return None;
        }
        let current = state.current.clone()?;
        let translation = state.begin(&current, Kind::Translation(target), translation_on);
        let romanization = state.begin(&current, Kind::Romanization, romanization_on);
        Some((current, translation, romanization))
    }) else {
        return;
    };

    refresh_loading(&data);
    if translation.is_none() && romanization.is_none() {
        return;
    }

    ctx.load(
        move |_| async move {
            let client = client();
            let translation_result = match (&translation, &client) {
                (None, _) => None,
                (Some(lines), Ok(client)) => Some(
                    translate_song(client, lines, target)
                        .await
                        .map_err(|e| e.to_string()),
                ),
                (Some(_), Err(e)) => Some(Err(e.clone())),
            };
            let romanization_result = match (&romanization, &client) {
                (None, _) => None,
                (Some(lines), Ok(client)) => {
                    Some(client.romanize(lines).await.map_err(|e| e.to_string()))
                }
                (Some(_), Err(e)) => Some(Err(e.clone())),
            };
            Answer {
                current,
                target,
                translation: translation_result,
                romanization: romanization_result,
            }
        },
        apply,
    );
}

impl Answer {
    /// Finish both jobs, returning errors to log only for decorations relevant to the view.
    fn finish(self, state: &mut State, target: &str) -> Option<(Option<String>, Option<String>)> {
        let show_translation = self.target == target && self.translation.is_some();
        let show_romanization = self.romanization.is_some();
        let translation_error = self.translation.and_then(|result| {
            state.finish(self.current.job(Kind::Translation(self.target)), result)
        });
        let romanization_error = self
            .romanization
            .and_then(|result| state.finish(self.current.job(Kind::Romanization), result));
        let relevant = (show_translation || show_romanization)
            && state.live
            && state
                .current
                .as_ref()
                .is_some_and(|current| current.generation == self.current.generation);
        relevant.then_some((
            translation_error.filter(|_| show_translation),
            romanization_error,
        ))
    }
}

fn apply(ctx: &Rc<Ctx>, ui: &crate::ui::AppWindow, answer: Answer) {
    let errors = STATE.with(|state| {
        answer.finish(
            &mut state.borrow_mut(),
            settings::lyrics_translation_target(),
        )
    });
    let data = ui.global::<LyricsData>();
    refresh_loading(&data);
    let Some((translation_error, romanization_error)) = errors else {
        crate::mini::lyrics_changed(ctx);
        return;
    };
    show_cached(&data, false);
    crate::mini::lyrics_changed(ctx);
    // A failure shows nothing: the lines stay as they are, and the next time these lyrics
    // come on screen they are asked for again.
    if let Some(error) = translation_error {
        log!("lyrics translation: {error}");
    }
    if let Some(error) = romanization_error {
        log!("lyrics romanization: {error}");
    }
}

/// Probe the first lines before sending the rest of a song in the target language.
async fn translate_song(
    client: &Client,
    lines: &[String],
    target: &str,
) -> Result<Batch, service::Error> {
    let split = first_chunk_len(lines);
    let mut batch = client.translate(&lines[..split], target).await?;
    if already_in_target(batch.detected_language.as_deref(), target) {
        batch.lines = vec![None; lines.len()];
        return Ok(batch);
    }
    if split < lines.len() {
        // A chorus already asked in the first request isn't sent again: it goes blank
        // here and takes the first answer for its text.
        let known: HashMap<&str, Option<String>> = lines[..split]
            .iter()
            .map(|line| line.trim())
            .zip(batch.lines.iter().cloned())
            .collect();
        let rest: Vec<String> = lines[split..]
            .iter()
            .map(|line| {
                if known.contains_key(line.trim()) {
                    String::new()
                } else {
                    line.clone()
                }
            })
            .collect();
        let answered = client.translate(&rest, target).await?;
        batch.lines.extend(
            lines[split..]
                .iter()
                .zip(answered.lines)
                .map(|(line, answer)| known.get(line.trim()).cloned().unwrap_or(answer)),
        );
    }
    Ok(batch)
}

/// The lines up to and including the `FIRST_CHUNK`th non-blank one.
fn first_chunk_len(lines: &[String]) -> usize {
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .nth(FIRST_CHUNK - 1)
        .map_or(lines.len(), |(index, _)| index + 1)
}

/// Whether the language Google detected is already `target`: the same language, unless
/// both name a region or script and those differ (`pt-PT` isn't `pt-BR`, `zh-TW` isn't
/// `zh-CN`). A bare `pt` counts for `pt-BR`: a Portuguese song needs no Portuguese line under
/// each line, so it sends no more than the first chunk, as an English song does for `en`.
fn already_in_target(detected: Option<&str>, target: &str) -> bool {
    let Some(detected) = detected else {
        return false;
    };
    let (language, detail) = detected.split_once(['-', '_']).unwrap_or((detected, ""));
    let (want, want_detail) = target.split_once(['-', '_']).unwrap_or((target, ""));
    language.eq_ignore_ascii_case(want)
        && (detail.is_empty() || want_detail.is_empty() || detail.eq_ignore_ascii_case(want_detail))
}

fn client() -> Result<Client, String> {
    static CLIENT: OnceLock<Result<Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| Client::new().map_err(|e| e.to_string()))
        .clone()
}

fn refresh_loading(data: &LyricsData) {
    let (translation, romanization) = STATE.with(|state| {
        let state = state.borrow();
        let Some(current) = &state.current else {
            return (false, false);
        };
        let has = |kind| state.jobs.contains(&current.job(kind));
        (
            has(Kind::Translation(settings::lyrics_translation_target())),
            has(Kind::Romanization),
        )
    });
    data.set_translation_loading(translation && data.get_translation_on());
    data.set_romanization_loading(romanization && data.get_romanization_on());
}

/// Hands the views what is kept for the lines showing; `at_once` for lines just swapped in.
fn show_cached(data: &LyricsData, at_once: bool) {
    let rows = STATE.with(|state| {
        let state = state.borrow();
        let current = state.current.as_ref()?;
        let cached = state.cache.get(&current.id)?;
        let translations = cached
            .answers
            .get(&Kind::Translation(settings::lyrics_translation_target()));
        let romanizations = cached.answers.get(&Kind::Romanization);
        let needless = translations.is_some_and(|lines| {
            !lines.is_empty() && lines.iter().all(|line| line.as_deref() == Some(""))
        });
        let rows = (0..cached.source.len())
            .map(|i| LyricDecoration {
                translation: translations
                    .and_then(|lines| lines[i].as_deref())
                    .unwrap_or("")
                    .into(),
                romanization: romanizations
                    .and_then(|lines| lines[i].as_deref())
                    .unwrap_or("")
                    .into(),
            })
            .collect::<Vec<_>>();
        Some((needless, rows))
    });
    if let Some((needless, rows)) = rows {
        data.set_translation_needless(needless);
        data.set_has_translation(rows.iter().any(|row| !row.translation.is_empty()));
        data.set_has_romanization(rows.iter().any(|row| !row.romanization.is_empty()));
        feed(data, rows, at_once);
    }
}

fn blank() -> LyricDecoration {
    LyricDecoration {
        translation: "".into(),
        romanization: "".into(),
    }
}

/// Hands `rows` over a few per frame (all `at_once`). Until its turn, a row keeps what the
/// views show for it (the same lines' rows, fewer answers), so a line never loses its text.
/// Rows the views show already aren't handed over again, and when every row shows, the model
/// stays: with Translate and Romanize off, as by default, a song's rows are all blank.
fn feed(data: &LyricsData, rows: Vec<LyricDecoration>, at_once: bool) {
    FEED.with(Timer::stop);
    let showing = data.get_decorations();
    let same_lines = showing.row_count() == rows.len();
    if same_lines
        && rows
            .iter()
            .enumerate()
            .all(|(index, row)| showing.row_data(index).as_ref() == Some(row))
    {
        return;
    }
    let first = if at_once {
        rows.len()
    } else {
        rows.len().min(FEED_ROWS)
    };
    let shown: Vec<LyricDecoration> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| match index < first {
            true => row.clone(),
            false if same_lines => showing.row_data(index).unwrap_or_else(blank),
            false => blank(),
        })
        .collect();
    let pending: Vec<(usize, LyricDecoration)> = rows
        .into_iter()
        .enumerate()
        .skip(first)
        .filter(|(index, row)| shown[*index] != *row)
        .collect();
    let model = Rc::new(VecModel::from(shown));
    data.set_decorations(ModelRc::from(model.clone()));
    if pending.is_empty() {
        return;
    }
    let weak = Rc::downgrade(&model);
    let pending = RefCell::new(pending.into_iter());
    FEED.with(|timer| {
        timer.start(TimerMode::Repeated, FEED_EVERY, move || {
            let Some(model) = weak.upgrade() else {
                FEED.with(Timer::stop);
                return;
            };
            let mut pending = pending.borrow_mut();
            for (index, row) in pending.by_ref().take(FEED_ROWS) {
                model.set_row_data(index, row);
            }
            if pending.len() == 0 {
                FEED.with(Timer::stop);
            }
        });
    });
}

/// The snapshots' made-up song: each line, its romanization and its English.
pub(super) const SNAPSHOT_LINES: [(&str, &str, &str); 11] = [
    (
        "夜明け前の街を歩く",
        "yoake mae no machi o aruku",
        "Walking through the town before dawn",
    ),
    (
        "誰もいない交差点",
        "dare mo inai kōsaten",
        "A crossing with no one there",
    ),
    (
        "今ここで歌っている",
        "ima koko de utatte iru",
        "I'm singing here right now",
    ),
    (
        "何度でも思い出す",
        "nando demo omoidasu",
        "I remember it again and again",
    ),
    (
        "七色にきらめいて",
        "nana-iro ni kirameite",
        "Shining in seven colours",
    ),
    (
        "明日へ歩き出す",
        "ashita e arukidasu",
        "I start walking towards tomorrow",
    ),
    (
        "遠い空の向こうまで",
        "tōi sora no mukō made",
        "All the way past the distant sky",
    ),
    (
        "君の声が聞こえる",
        "kimi no koe ga kikoeru",
        "I can hear your voice",
    ),
    (
        "消えない光を抱いて",
        "kienai hikari o daite",
        "Holding a light that won't go out",
    ),
    ("風の中で", "kaze no naka de", "In the wind"),
    ("もう一度", "mō ichido", "One more time"),
];

/// `--snapshot now-playing-lyrics-full-enriched` (and `-translating`): both on without
/// asking the network, the answers in, or the English still on its way. `show_for_snapshot`
/// has already put `SNAPSHOT_LINES` on screen.
pub(super) fn show_for_snapshot(data: &LyricsData, translating: bool) {
    FEED.with(Timer::stop);
    data.set_translation_on(true);
    data.set_romanization_on(!translating);
    data.set_has_non_latin(true);
    data.set_romanization_loading(false);
    let kept = STATE.with(|state| {
        let mut state = state.borrow_mut();
        let Some(current) = state.current.clone() else {
            return false;
        };
        if translating {
            state
                .jobs
                .insert(current.job(Kind::Translation(settings::lyrics_translation_target())));
        }
        let Some(cached) = state.cache.get_mut(&current.id) else {
            return false;
        };
        if !translating {
            cached.answers.insert(
                Kind::Romanization,
                SNAPSHOT_LINES.iter().map(|l| Some(l.1.into())).collect(),
            );
            cached.answers.insert(
                Kind::Translation(settings::lyrics_translation_target()),
                SNAPSHOT_LINES.iter().map(|l| Some(l.2.into())).collect(),
            );
        }
        true
    });
    if kept {
        show_cached(data, false);
        refresh_loading(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| (*t).to_string()).collect()
    }

    const EN: Kind = Kind::Translation("en");
    const PT_BR: Kind = Kind::Translation("pt-BR");

    /// Only entries the service answered for are worth keeping (`lines_changed`).
    #[test]
    fn an_entry_is_kept_only_for_what_the_service_answered() {
        let mut fresh = Cached::new(lines(&["朝起きて", "", "Good morning"]), 1, None);
        assert!(fresh.pending(EN).is_some());
        assert!(fresh.pending(Kind::Romanization).is_some());
        assert!(!fresh.answered(), "nothing asked yet");
        let mut romanized = fresh.clone();
        romanized.answers.get_mut(&Kind::Romanization).unwrap()[0] = Some("asa okite".into());
        assert!(romanized.answered());
        let mut translated = fresh;
        translated.answers.get_mut(&EN).unwrap()[2] = Some(String::new());
        assert!(translated.answered(), "an empty answer is an answer");
    }

    #[test]
    fn lines_swapped_in_keep_what_was_found_for_the_same_text_and_ask_only_for_the_rest() {
        let old = Cached {
            source: lines(&["朝起きて 今日は", "", "好奇心"]),
            generation: 1,
            answers: HashMap::from([
                (
                    EN,
                    vec![Some("This morning".into()), Some(String::new()), None],
                ),
                (PT_BR, vec![Some("Manhã".into()), Some(String::new()), None]),
                (
                    Kind::Romanization,
                    vec![Some("asa okite".into()), Some(String::new()), None],
                ),
            ]),
        };
        // The same lines, spaced otherwise: nothing found is asked for again.
        let mut same = Cached::new(lines(&["朝起きて今日は", ""]), 2, Some(&old));
        assert_eq!(
            same.answers[&EN],
            [Some("This morning".into()), Some(String::new())]
        );
        assert_eq!(
            same.answers[&Kind::Romanization],
            [Some("asa okite".into()), Some(String::new())]
        );
        assert_eq!(same.answers[&PT_BR][0].as_deref(), Some("Manhã"));
        assert_eq!(same.pending(EN), None, "asked again");
        assert_eq!(same.pending(Kind::Romanization), None, "asked again");
        // A new line (and one never answered): only those are sent, the rest blank.
        let mut swapped = Cached::new(
            lines(&["♪", "朝起きて今日は", "好奇心", "Hey"]),
            2,
            Some(&old),
        );
        assert_eq!(
            swapped.pending(EN),
            Some(lines(&["♪", "", "好奇心", "Hey"]))
        );
        assert_eq!(
            swapped.pending(Kind::Romanization),
            Some(lines(&["", "", "好奇心", ""])),
            "a line in Latin script needs no romanization"
        );
        // Their answers fill those lines only, no answer as nothing to add.
        let batch = Batch {
            lines: vec![
                None,
                Some("Not this".into()),
                Some("Curiosity".into()),
                None,
            ],
            detected_language: Some("ja".into()),
        };
        merge(swapped.answers.get_mut(&EN).unwrap(), batch);
        assert_eq!(
            swapped.answers[&EN],
            [
                Some(String::new()),
                Some("This morning".into()),
                Some("Curiosity".into()),
                Some(String::new())
            ]
        );
        assert_eq!(swapped.pending(EN), None);
    }

    #[test]
    fn the_first_request_holds_the_first_eight_sung_lines() {
        let mut lines: Vec<String> = (0..12).map(|n| format!("line {n}")).collect();
        lines.insert(2, String::new());
        lines.insert(5, "  ".into());
        assert_eq!(first_chunk_len(&lines), 10);
        assert_eq!(first_chunk_len(&lines[..4]), 4);
    }

    #[test]
    fn switching_targets_reuses_pending_and_completed_work_in_any_order() {
        let source = lines(&["朝"]);
        let current = Current {
            id: TrackId("test".into()),
            generation: 1,
        };
        let mut state = State::default();
        state
            .cache
            .insert(current.id.clone(), Cached::new(source.clone(), 1, None));
        assert!(state.begin(&current, EN, true).is_none(), "hidden lyrics");
        state.live = true;
        assert!(
            state.begin(&current, PT_BR, false).is_none(),
            "translation off"
        );
        assert!(state.jobs.is_empty());

        for kind in [EN, Kind::Romanization, PT_BR] {
            assert_eq!(state.begin(&current, kind, true), Some(source.clone()));
        }
        assert!(
            state.begin(&current, EN, true).is_none(),
            "English already in flight"
        );
        let reply = |text: &str| {
            Ok(Batch {
                lines: vec![Some(text.to_owned())],
                detected_language: None,
            })
        };
        for (kind, text) in [
            (PT_BR, "Manhã"),
            (Kind::Romanization, "asa"),
            (EN, "Morning"),
        ] {
            assert!(state.finish(current.job(kind), reply(text)).is_none());
            assert!(
                state.begin(&current, kind, true).is_none(),
                "cached answer was requested again"
            );
        }
        let answers = &state.cache[&current.id].answers;
        assert_eq!(answers[&PT_BR][0].as_deref(), Some("Manhã"));
        assert_eq!(answers[&EN][0].as_deref(), Some("Morning"));
        assert_eq!(answers[&Kind::Romanization][0].as_deref(), Some("asa"));
        assert!(state.jobs.is_empty());

        // An older source's reply cannot fill a new generation's empty translation.
        let next = Current {
            generation: 2,
            ..current.clone()
        };
        state
            .cache
            .insert(next.id.clone(), Cached::new(source.clone(), 2, None));
        assert!(state.begin(&next, EN, true).is_some());
        assert!(state.finish(current.job(EN), reply("Stale")).is_none());
        assert_eq!(state.cache[&next.id].answers[&EN][0], None);
        assert!(state.jobs.contains(&next.job(EN)));
    }

    #[test]
    fn a_mixed_answer_keeps_the_romanization_and_drops_the_old_targets_error() {
        let current = Current {
            id: TrackId("test".into()),
            generation: 1,
        };
        let mut state = State {
            live: true,
            current: Some(current.clone()),
            ..State::default()
        };
        state.cache.insert(
            current.id.clone(),
            Cached::new(lines(&["朝"]), current.generation, None),
        );
        for kind in [EN, Kind::Romanization] {
            assert!(state.begin(&current, kind, true).is_some());
        }
        let answer = Answer {
            current: current.clone(),
            target: "en",
            translation: Some(Err("old target failed".into())),
            romanization: Some(Ok(Batch {
                lines: vec![Some("asa".into())],
                detected_language: None,
            })),
        };
        assert_eq!(answer.finish(&mut state, "pt-BR"), Some((None, None)));
        assert!(state.jobs.is_empty());
        assert_eq!(
            state.cache[&current.id].answers[&Kind::Romanization][0].as_deref(),
            Some("asa")
        );
        assert!(
            state.begin(&current, EN, true).is_some(),
            "the failed translation can be retried"
        );
    }

    #[test]
    fn a_late_translation_is_cached_without_replacing_the_visible_language() {
        use crate::lyrics::{self, SnapshotLyrics};
        use crate::snapshot::Scene;

        let scene = Scene::new(1568, 900, true, false).expect("scene");
        scene.play(false).expect("player");
        scene.open("now-playing").expect("now playing");
        let data = scene.ui.global::<LyricsData>();
        data.set_full(true);
        lyrics::show_for_snapshot(&scene.ctx, SnapshotLyrics::Synced);
        data.invoke_decorations_live_changed(true);
        data.invoke_set_translation(true);
        // The fixture suppresses network work. Queue the two jobs and deliver their
        // answers through the normal UI completion path, newest first.
        let (current, source) = STATE.with(|state| {
            let mut state = state.borrow_mut();
            let current = state.current.clone().unwrap();
            let source = state.cache[&current.id].source.clone();
            assert!(state.begin(&current, EN, true).is_some());
            (current, source)
        });
        // The list: Same as the app (English here), English, Português (Brasil).
        data.invoke_pick_translation_target(2);
        STATE.with(|state| assert!(state.borrow_mut().begin(&current, PT_BR, true).is_some()));
        let deliver = |target: &'static str, text: &str| {
            apply(
                &scene.ctx,
                &scene.ui,
                Answer {
                    current: current.clone(),
                    target,
                    translation: Some(Ok(Batch {
                        lines: vec![Some(text.into()); source.len()],
                        detected_language: None,
                    })),
                    romanization: None,
                },
            );
        };
        let first = source
            .iter()
            .position(|line| !line.trim().is_empty())
            .unwrap();
        let shown = || data.get_decorations().row_data(first).unwrap().translation;
        data.invoke_pick_translation_target(0);
        data.invoke_pick_translation_target(2);
        deliver("pt-BR", "Relógio azul");
        assert_eq!(shown().as_str(), "Relógio azul");
        deliver("en", "Blue clock");
        assert_eq!(shown().as_str(), "Relógio azul");
        assert!(!data.get_translation_loading());
        data.invoke_pick_translation_target(1);
        assert_eq!(shown().as_str(), "Blue clock");
    }

    /// Serve one local response per expected batch. Record the HTTP request line before
    /// replying so the test can check the target that actually reached the wire.
    fn stand_in(
        language: &'static str,
        sizes: &[usize],
    ) -> (Client, std::sync::mpsc::Receiver<String>) {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a local port");
        let base = format!("http://{}/translate_a", listener.local_addr().unwrap());
        let (sent, requests) = std::sync::mpsc::channel();
        let sizes = sizes.to_vec();
        std::thread::spawn(move || {
            for size in sizes {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                sent.send(request.trim_end().to_owned()).unwrap();
                let mut length = 0;
                for header in reader.by_ref().lines() {
                    let header = header.unwrap();
                    if header.is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:")
                    {
                        length = value.trim().parse().unwrap();
                    }
                }
                reader.read_exact(&mut vec![0; length]).unwrap();
                let body = serde_json::to_string(&vec![["Translated", language]; size]).unwrap();
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (Client::with_base(&base).expect("client"), requests)
    }

    #[tokio::test]
    async fn only_a_matching_source_stops_after_the_first_batch() {
        let lines: Vec<String> = (0..10).map(|n| format!("sample line {n}")).collect();
        for (target, detected, early) in [
            ("en", "en", true),
            ("en", "en-GB", true),
            ("en", "pt", false),
            ("pt-BR", "en", false),
            ("pt-BR", "pt", true),
            ("pt-BR", "pt-PT", false),
            ("pt-BR", "pt-BR", true),
            ("zh-CN", "zh-TW", false),
        ] {
            let sizes: &[usize] = if early { &[8] } else { &[8, 2] };
            let (client, requests) = stand_in(detected, sizes);
            let batch = translate_song(&client, &lines, target)
                .await
                .expect("an answer");
            assert_eq!(batch.lines.len(), lines.len());
            assert!(batch.lines.iter().all(|line| line.is_none() == early));
            assert_eq!(batch.detected_language.as_deref(), Some(detected));
            let request = format!("POST /translate_a/t?client=gtx&sl=auto&tl={target} HTTP/1.1");
            assert_eq!(
                requests.try_iter().collect::<Vec<_>>(),
                vec![request; sizes.len()]
            );
        }
    }
}
