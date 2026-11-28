//! The bottom bar: the `Player` global from the controller's state, the transport sent
//! back as `Action`s and `UiCommand`-equivalent inputs, and the integrations (media card,
//! taskbar, tray) fed from the same state.
//!
//! The position advances on a timer aligned to whole seconds of playback, and in between to
//! the seek line's physical pixels (`next_step`): the times change once a second, the line's
//! end moves a pixel at a time, and nothing ticks while paused. While the window is
//! minimized the timer keeps time but leaves the properties alone; while it shows nothing at
//! all (minimised or in the tray) and the tray's mini player is closed, the timer stops, and
//! the time is brought up to date when either shows (`showing`). The mini player, when open,
//! follows the same state and tick (`mini`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use featherplay_core::model::{LikeStatus, RepeatMode, Track, TrackId};
use featherplay_core::tr;
use featherplay_integrations::NowPlaying;
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::app::Ctx;
use crate::controller::{Action, Mark, PlayerState, now_playing};
use crate::ui::{AppWindow, Player, Repeat, SilenceSpan, Theme};
use crate::ui_bridge::{artist_names, shown, shown_duration};
use crate::{mini, not_for_me, shell};

#[derive(Default)]
struct Clock {
    /// Position at `since` (on `slint_now`'s clock), and whether it advances (sound is
    /// playing).
    at: Cell<Duration>,
    since: Cell<Option<Duration>>,
    /// The playback speed: the song's seconds per second since `since` (unset: 1).
    speed: Cell<f32>,
    duration: Cell<Option<Duration>>,
    has_track: Cell<bool>,
    timer: Timer,
    /// The whole second of the song the times last showed (`elapsed`).
    secs: Cell<u64>,
    cover_url: RefCell<String>,
    /// The track whose names and length the bar shows: they're made again only when it
    /// changes, not with every state (a pause, a seek, a like).
    shown: RefCell<Option<Track>>,
}

impl Clock {
    fn speed(&self) -> f32 {
        let s = self.speed.get();
        if s > 0.0 { s } else { 1.0 }
    }

    fn now(&self) -> Duration {
        let played = self
            .since
            .get()
            .map(|s| slint_now().saturating_sub(s))
            .unwrap_or_default();
        let at = self.at.get() + played.mul_f32(self.speed());
        match self.duration.get() {
            Some(d) => at.min(d),
            None => at,
        }
    }
}

thread_local! {
    static CLOCK: Rc<Clock> = Rc::new(Clock::default());
}

/// Slint's clock, the one the bar's timer runs on: real time in the app, and in the tests the
/// frozen clock they step. On the system's clock instead, the time text changed at frames set
/// by how fast the machine ran, under a frozen clock (2026-11-20). Before Slint has a
/// platform, the time since the first call.
fn slint_now() -> Duration {
    i_slint_core::context::with_global_context(
        || Err(i_slint_core::platform::PlatformError::NoPlatform),
        |ctx| ctx.platform().duration_since_start(),
    )
    .unwrap_or_else(|_| {
        static FIRST: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        FIRST.get_or_init(std::time::Instant::now).elapsed()
    })
}

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let player = ui.global::<Player>();
    let c = ctx.clone();
    // The same inputs as the media keys, through the controller's player.
    player.on_toggle(move || c.send(Action::Toggle));
    let c = ctx.clone();
    player.on_next(move || c.send(Action::Next));
    let c = ctx.clone();
    player.on_previous(move || c.send(Action::Previous));
    player.on_silence_end(|spans, at, min| {
        silence_end(spans.iter().map(|s| (s.start, s.end)), at, min).unwrap_or(0.0)
    });
    let c = ctx.clone();
    player.on_seek(move |fraction| {
        let Some(d) = CLOCK.with(|k| k.duration.get()) else {
            return;
        };
        let to = d.mul_f64(f64::from(fraction.clamp(0.0, 1.0)));
        // Shown at once; the controller's state follows.
        CLOCK.with(|k| {
            k.at.set(to);
            if k.since.get().is_some() {
                k.since.set(Some(slint_now()));
            }
        });
        show_position(&c, to);
        c.send(Action::SeekTo(to));
    });
    let c = ctx.clone();
    player.on_set_volume(move |value, save| {
        let value = value.clamp(0.0, 1.0);
        if let Some(ui) = c.window() {
            ui.global::<Player>().set_volume(value);
        }
        c.send(Action::SetVolume { value, save });
    });
    let c = ctx.clone();
    player.on_toggle_like(move || {
        let Some(ui) = c.window() else { return };
        let p = ui.global::<Player>();
        if !p.get_has_track() || c.needs_account(tr!("Sign in to like songs")) {
            return;
        }
        let liked = !p.get_liked();
        // Flipped at once; the controller sends the state back (reverted on failure).
        p.set_liked(liked);
        // A like replaces a dislike, and removing one leaves no rating.
        p.set_disliked(false);
        let status = if liked {
            LikeStatus::Like
        } else {
            LikeStatus::Indifferent
        };
        let id = TrackId(p.get_track_id().into());
        c.send(Action::Rate(id.clone(), status));
        // A page shown again by Back reads its likes from there (`pages::ahead`).
        crate::song_menu::remember_rating(&id, status);
    });
    let c = ctx.clone();
    player.on_not_for_me(move || not_for_me::start(&c));
    let c = ctx.clone();
    player.on_toggle_shuffle(move || {
        let on = c.with_player(|s| s.is_some_and(|s| !s.shuffle));
        c.send(Action::SetShuffle(on));
    });
    let c = ctx.clone();
    player.on_cycle_repeat(move || {
        let next = match c.with_player(|s| s.map(|s| s.repeat)).unwrap_or_default() {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
        c.send(Action::SetRepeat(next));
    });
}

/// Shows the controller's state in the bar and on the integrations.
pub fn apply(ctx: &Rc<Ctx>, state: &PlayerState) {
    let Some(ui) = ctx.window() else { return };
    crate::sleep::follow(ctx, state);
    let p = ui.global::<Player>();
    p.set_volume(state.volume);
    p.set_playing(state.playing);
    p.set_loading(state.loading);
    p.set_shuffle(state.shuffle);
    p.set_radio(state.radio);
    p.set_repeat(match state.repeat {
        RepeatMode::Off => Repeat::Off,
        RepeatMode::All => Repeat::All,
        RepeatMode::One => Repeat::One,
    });

    let clock = CLOCK.with(Rc::clone);
    let Some(track) = &state.current else {
        p.set_has_track(false);
        p.set_title("".into());
        p.set_artist("".into());
        p.set_cover(Default::default());
        p.set_disliked(false);
        clock.timer.stop();
        crate::memory::playing(false);
        clock.cover_url.borrow_mut().clear();
        clock.shown.borrow_mut().take();
        clock.has_track.set(false);
        shell::idle();
        shell::set_tray_menu(&p);
        mini::update(ctx);
        crate::quick_search::update(ctx);
        return;
    };
    p.set_has_track(true);
    if clock.shown.borrow().as_ref() != Some(track) {
        show_track(&p, track);
        *clock.shown.borrow_mut() = Some(track.clone());
    }
    p.set_liked(track.like == LikeStatus::Like);
    p.set_disliked(track.like == LikeStatus::Dislike);
    let duration = track.duration;

    let url = track.thumbnail.clone().unwrap_or_default();
    if *clock.cover_url.borrow() != url {
        *clock.cover_url.borrow_mut() = url.clone();
        p.set_cover(Default::default());
        p.set_cover_url(url.as_str().into());
        load_cover(ctx, &ui, &url);
    }

    clock.has_track.set(true);
    clock.at.set(state.position);
    clock.speed.set(state.speed);
    clock.since.set(state.audible.then(slint_now));
    clock.duration.set(duration);
    crate::memory::playing(state.audible);
    show_position(ctx, state.position);
    schedule(ctx);

    shell::apply(NowPlaying {
        speed: state.speed,
        ..now_playing(track, state.playing, state.position)
    });
    shell::set_tray_menu(&p);
    mini::update(ctx);
    crate::quick_search::update(ctx);
}

/// The bar's cover size, logical pixels: the size it's drawn at (`Theme.bar-cover`).
pub fn cover_px(ui: &AppWindow) -> u32 {
    ui.global::<Theme>().get_bar_cover().round().max(1.0) as u32
}

/// Loads the bar's cover at `url`; set if it's still the song's when it comes.
fn load_cover(ctx: &Ctx, ui: &AppWindow, url: &str) {
    let weak = ui.as_weak();
    let wanted = url.to_string();
    ctx.covers.load(url, cover_px(ui), move |img| {
        let still = CLOCK.with(|k| *k.cover_url.borrow() == wanted);
        if still && let Some(ui) = weak.upgrade() {
            ui.global::<Player>().set_cover(img);
        }
    });
}

/// A new scale (`Ctx::set_scale`): the song's cover is asked for at it, the one shown kept
/// until it comes.
pub fn cover_again(ctx: &Ctx) {
    let url = CLOCK.with(|k| k.cover_url.borrow().clone());
    if let Some(ui) = ctx.window()
        && !url.is_empty()
    {
        load_cover(ctx, &ui, &url);
    }
}

/// The track's names, links and length in the bar.
fn show_track(p: &Player, track: &Track) {
    p.set_track_id(track.id.0.as_str().into());
    p.set_title(shown(&track.display_title()));
    p.set_artist(shown(&artist_names(&track.artists)));
    p.set_artist_id(
        track
            .artists
            .iter()
            .find_map(|a| a.id.as_ref())
            .map(|id| id.0.as_str())
            .unwrap_or_default()
            .into(),
    );
    p.set_album(shown(
        track
            .album
            .as_ref()
            .map(|a| a.title.as_str())
            .unwrap_or_default(),
    ));
    p.set_album_id(
        track
            .album
            .as_ref()
            .map(|a| a.id.0.as_str())
            .unwrap_or_default()
            .into(),
    );
    p.set_duration_s(track.duration.map(|d| d.as_secs_f32()).unwrap_or(0.0));
    p.set_total(track.duration.map(shown_duration).unwrap_or_default());
}

/// The most marks the seek line draws: a song with more gaps keeps its longest.
const MAX_MARKS: usize = 32;

/// What Skip silence drops from the current track, for the seek bar (`Player.silences`):
/// (start, end) fractions of the duration, in order, `MAX_MARKS` at most. Sent only when
/// they change.
pub fn show_silences(ctx: &Ctx, marks: &[Mark]) {
    let Some(ui) = ctx.window() else { return };
    let mut kept = marks.to_vec();
    if kept.len() > MAX_MARKS {
        kept.sort_by(|a, b| (b.1 - b.0).total_cmp(&(a.1 - a.0)));
        kept.truncate(MAX_MARKS);
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let spans: Vec<SilenceSpan> = kept
        .into_iter()
        .map(|(start, end)| SilenceSpan { start, end })
        .collect();
    ui.global::<Player>()
        .set_silences(ModelRc::new(VecModel::from(spans)));
}

/// The end of the mark drawn under `at`, if any, for the seek line's tip and its click
/// (`Player.silence-end`). All in fractions of the line; a mark shorter than `min` is drawn
/// `min` long, from the line's start or to its end when it touches one, else centred on
/// itself (within the line), as `SeekLine` draws it. Where two drawn marks overlap, the
/// later one, drawn on top, wins.
pub fn silence_end(spans: impl IntoIterator<Item = Mark>, at: f32, min: f32) -> Option<f32> {
    spans
        .into_iter()
        .filter_map(|(start, end)| {
            let (from, to) = if end - start >= min {
                (start, end)
            } else if start <= 0.0 {
                (0.0, min)
            } else if end >= 1.0 {
                (1.0 - min, 1.0)
            } else {
                // Not `clamp`: it panics when the line is shorter than `min`.
                let from = ((start + end - min) / 2.0).min(1.0 - min).max(0.0);
                (from, from + min)
            };
            (from..=to).contains(&at).then_some(end)
        })
        .last()
}

/// Where the current track is now (it advances while sound plays), or `None` with nothing
/// to play.
pub fn position() -> Option<Duration> {
    CLOCK.with(|k| k.has_track.get().then(|| k.now()))
}

/// Sets the position properties (one redraw).
fn show_position(ctx: &Ctx, at: Duration) {
    CLOCK.with(|k| k.secs.set(at.as_secs()));
    let Some(ui) = ctx.window() else { return };
    let p = ui.global::<Player>();
    p.set_position_s(at.as_secs_f32());
    p.set_line_s(at.as_secs_f32());
    p.set_elapsed(shown_duration(at));
}

/// The seek line's next step never comes sooner than a frame at 30 Hz: a pixel at a time still
/// looks continuous, and a short song on a long line costs at most 30 small redraws a second,
/// also while another window covers this one.
const MIN_STEP: Duration = Duration::from_micros(33_334);

/// How much of the song plays from `at` until the seek line's end, `px` physical pixels long
/// for a song of `duration`, reaches its next pixel, or until the next whole second (the time
/// shown) if that comes first. Without a line or a length, the next whole second.
pub fn next_step(at: Duration, duration: Option<Duration>, px: f32) -> Duration {
    let second = Duration::from_millis(1000 - (at.as_millis() % 1000) as u64);
    let Some(d) = duration.filter(|d| !d.is_zero() && px >= 1.0) else {
        return second;
    };
    let per_px = d.as_secs_f64() / f64::from(px);
    let now = at.as_secs_f64();
    let next = ((now / per_px).floor() + 1.0) * per_px;
    second.min(Duration::from_secs_f64(next - now))
}

/// The physical length of the longest seek line that shows the clock: the bar's while the
/// window shows, the mini player's while it's open; 0 for none (or one being dragged).
fn line_px(ctx: &Ctx, minimized: bool) -> f32 {
    let bar = ctx
        .window()
        .filter(|_| !minimized && !crate::memory::is_hidden())
        .map_or(0.0, |ui| ui.global::<Player>().get_line_px());
    bar.max(mini::line_px())
}

/// The window shows again, or the mini player opened: the time shown is brought up to date
/// and ticks on while sound plays (`schedule` stops while nothing shows it).
pub fn showing(ctx: &Rc<Ctx>) {
    let clock = CLOCK.with(Rc::clone);
    if !clock.has_track.get() {
        return;
    }
    let at = clock.now();
    show_position(ctx, at);
    mini::tick(at, true);
    schedule(ctx);
}

/// Ticks while sound plays and something shows the time (the window, or the mini player): at
/// the next whole second of playback, or sooner where the seek line's end reaches its next
/// physical pixel (`next_step`). Only the line moves then; the times change by the second.
fn schedule(ctx: &Rc<Ctx>) {
    let clock = CLOCK.with(Rc::clone);
    if clock.since.get().is_none() || (crate::memory::is_hidden() && !mini::is_open()) {
        clock.timer.stop();
        return;
    }
    let minimized = ctx.window().is_some_and(|ui| ui.window().is_minimized());
    let step = next_step(clock.now(), clock.duration.get(), line_px(ctx, minimized));
    // The song's next step comes sooner when it plays faster.
    let wait = step.div_f32(clock.speed()).max(MIN_STEP) + Duration::from_millis(5);
    let weak = Rc::downgrade(ctx);
    clock.timer.start(TimerMode::SingleShot, wait, move || {
        let Some(ctx) = weak.upgrade() else { return };
        let minimized = ctx.window().is_some_and(|ui| ui.window().is_minimized());
        let at = CLOCK.with(|k| k.now());
        let second = CLOCK.with(|k| k.secs.replace(at.as_secs())) != at.as_secs();
        if !minimized {
            if second {
                show_position(&ctx, at);
            } else if let Some(ui) = ctx.window() {
                ui.global::<Player>().set_line_s(at.as_secs_f32());
            }
        }
        mini::tick(at, second);
        schedule(&ctx);
    });
}
