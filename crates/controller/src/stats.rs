//! The Stats page's numbers, from the play record (`featherplay_store::stats`): a period's
//! figures, days, tops, hours and moments (`view`), and the all-time counts the artist and
//! album headers and the song menu show (`counts`). Read and tallied off the UI thread.
//!
//! Times are the plays' local time (start plus the offset kept with it), so a period is the
//! calendar's as the user lived it. A play is 30 s heard (`PlayRecord::is_play`); time
//! listened is the seconds heard, skips included.
//!
//! `CACHE` keeps the all-time index (a count and the first play of each song, artist and
//! album) and the current month's lines, built on the first ask. Every line written goes
//! through `save` under the same lock, so they stay in step with the files.

pub mod import;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use featherplay_core::model::{
    AlbumId, AlbumRef, ArtistId, ArtistRef, LikeStatus, Track, TrackId, VideoType,
};
use featherplay_core::sync::LockExt;
use featherplay_store::stats::{self, Kind, PlayRecord, Tally, civil, days_from_civil};

const DAY: i64 = 86_400;
/// The most top songs a period lists ("Show all").
pub const MAX_SONGS: usize = 100;
/// Artists and albums: as many tiles as the widest row.
pub const MAX_TILES: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    Week,
    #[default]
    Month,
    Year,
    All,
}

/// A period, `back` steps before the current one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ask {
    pub period: Period,
    pub back: u32,
}

/// The wall clock now: seconds since 1970 as local time reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now(pub i64);

impl Now {
    pub fn current() -> Now {
        let t = featherplay_platform::system::local_time();
        Now(
            days_from_civil(t.year.into(), t.month.into(), t.day.into()) * DAY
                + i64::from(t.hour) * 3600
                + i64::from(t.minute) * 60
                + i64::from(t.second),
        )
    }

    pub fn today(self) -> i64 {
        self.0.div_euclid(DAY)
    }
}

/// A play's local time, in seconds since 1970.
pub fn local(r: &PlayRecord) -> i64 {
    r.start + i64::from(r.tz) * 60
}

/// What the page shows for a song, an artist or an album.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    pub plays: u32,
    /// The first play's local time.
    pub first: i64,
}

/// All-time plays and first plays, by song (the id that played), artist (id, else name) and
/// album (id). Only plays count.
#[derive(Clone, Debug, Default)]
pub struct Index {
    songs: HashMap<String, Seen>,
    artists: HashMap<String, (Seen, String)>,
    albums: HashMap<String, Seen>,
    /// The first line's local day, play or not.
    first_day: Option<i64>,
    /// Lines brought in from ListenBrainz.
    pub brought_in: u32,
    /// The newest of them, local time.
    pub brought_in_last: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CountOf {
    Song,
    Artist,
    Album,
}

impl Index {
    pub fn of(rows: &[PlayRecord]) -> Index {
        let mut index = Index::default();
        rows.iter().for_each(|r| index.add(r));
        index
    }

    fn add(&mut self, r: &PlayRecord) {
        let at = local(r);
        let day = at.div_euclid(DAY);
        self.first_day = Some(self.first_day.map_or(day, |d| d.min(day)));
        if r.src.is_some() {
            self.brought_in += 1;
            self.brought_in_last = Some(self.brought_in_last.map_or(at, |t| t.max(at)));
        }
        if !r.is_play() {
            return;
        }
        let seen = |s: &mut Seen| {
            s.first = if s.plays == 0 { at } else { s.first.min(at) };
            s.plays += 1;
        };
        seen(self.songs.entry(r.song_key().to_string()).or_default());
        for (key, name) in artist_keys(r) {
            let e = self.artists.entry(key.to_string()).or_default();
            seen(&mut e.0);
            if e.1.is_empty() {
                e.1 = name.to_string();
            }
        }
        if let Some(a) = &r.album {
            seen(self.albums.entry(a.id.clone()).or_default());
        }
    }

    pub fn get(&self, of: CountOf, key: &str) -> Option<Seen> {
        match of {
            CountOf::Song => self.songs.get(key).copied(),
            CountOf::Artist => self.artists.get(key).map(|a| a.0),
            CountOf::Album => self.albums.get(key).copied(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.first_day.is_none()
    }
}

/// Each artist credited once: its key (id, else name) and name.
fn artist_keys(r: &PlayRecord) -> Vec<(&str, &str)> {
    let mut keys: Vec<(&str, &str)> = Vec::with_capacity(r.artists.len());
    for a in &r.artists {
        let key = a.id.as_deref().unwrap_or(&a.name);
        if !key.is_empty() && !keys.iter().any(|(k, _)| *k == key) {
            keys.push((key, &a.name));
        }
    }
    keys
}

/// One bar: a day, a month or a year.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    /// Its first local day.
    pub day: i64,
    pub unit: Unit,
    pub heard: u64,
    /// Still to come.
    pub future: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Day,
    Month,
    Year,
}

/// A song, artist or album at the top: its latest line names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Top {
    pub tally: Tally,
    pub record: PlayRecord,
    /// The artist's key and name (artists only).
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub ask: Ask,
    /// The period's local days, `[from, to)`.
    pub from: i64,
    pub to: i64,
    pub today: i64,
    pub can_back: bool,
    /// No line at all, in any period.
    pub nothing: bool,
    pub total: Tally,
    /// Artists played.
    pub artists_played: u32,
    pub new_songs: u32,
    pub new_artists: u32,
    /// The first artist new in the period, and when.
    pub first_new_artist: Option<(String, i64)>,
    pub slots: Vec<Slot>,
    /// Days in the period so far, since the record's first day, for the daily average.
    pub days_so_far: i64,
    pub songs: Vec<Top>,
    pub artists: Vec<Top>,
    pub albums: Vec<Top>,
    pub by_hour: [u64; 24],
    pub by_weekday: [u64; 7],
    /// The busiest 3 hours' first hour, and the busiest weekday (Monday 0).
    pub peak_hour: Option<u8>,
    pub peak_weekday: Option<u8>,
    /// The longest run of days with a play: its first day and length (latest on a tie).
    pub streak: Option<(i64, u32)>,
    /// The day with the most heard.
    pub busiest: Option<(i64, u64)>,
    /// The period's first line, and its local time.
    pub first: Option<(PlayRecord, i64)>,
    /// Lines brought in from ListenBrainz, all time.
    pub brought_in: u32,
    /// The record's first local day.
    pub first_day: Option<i64>,
}

impl View {
    pub fn can_forward(&self) -> bool {
        self.ask.back > 0 && self.ask.period != Period::All
    }
}

/// The period's local days, `[from, to)`. All time runs from the first line's day.
pub fn range(ask: Ask, now: Now, first_day: Option<i64>) -> (i64, i64) {
    let today = now.today();
    let back = i64::from(ask.back);
    match ask.period {
        Period::Week => {
            let monday = today - (today + 3).rem_euclid(7) - 7 * back;
            (monday, monday + 7)
        }
        Period::Month => {
            let (y, m, _) = civil(today);
            let months = y * 12 + i64::from(m) - 1 - back;
            let (y, m) = (months.div_euclid(12), months.rem_euclid(12) as u32 + 1);
            (
                days_from_civil(y, m, 1),
                next_month(days_from_civil(y, m, 1)),
            )
        }
        Period::Year => {
            let y = civil(today).0 - back;
            (days_from_civil(y, 1, 1), days_from_civil(y + 1, 1, 1))
        }
        Period::All => (first_day.unwrap_or(today).min(today), today + 1),
    }
}

fn next_month(day: i64) -> i64 {
    let (y, m, _) = civil(day);
    if m == 12 {
        days_from_civil(y + 1, 1, 1)
    } else {
        days_from_civil(y, m + 1, 1)
    }
}

/// The view of `rows` (the period's lines, oldest first) for `ask`, with the all-time `index`.
pub fn compute(rows: &[PlayRecord], index: &Index, ask: Ask, now: Now) -> View {
    let (from, to) = range(ask, now, index.first_day);
    let today = now.today();
    let summary = stats::summarise(rows);
    let tops = |list: &[stats::Top], n: usize| -> Vec<Top> {
        list.iter()
            .filter(|t| t.tally.plays > 0)
            .take(n)
            .map(|t| Top {
                tally: t.tally,
                record: rows[t.latest].clone(),
                key: t.key.clone(),
                name: artist_keys(&rows[t.latest])
                    .into_iter()
                    .find(|(k, _)| *k == t.key)
                    .map(|(_, n)| n.to_string())
                    .unwrap_or_default(),
            })
            .collect()
    };
    let (lo, hi) = (from * DAY, to * DAY);
    let fresh = |s: &Seen| (lo..hi).contains(&s.first);
    let first_new_artist = index
        .artists
        .values()
        .filter(|(s, _)| fresh(s))
        .min_by_key(|(s, _)| s.first)
        .map(|(s, name)| (name.clone(), s.first));

    // Heard by day, and the days with a play.
    let mut by_day: HashMap<i64, u64> = HashMap::new();
    let mut played: HashSet<i64> = HashSet::new();
    for r in rows {
        let day = local(r).div_euclid(DAY);
        *by_day.entry(day).or_default() += u64::from(r.heard);
        if r.is_play() {
            played.insert(day);
        }
    }
    let streak = longest_run(&played);
    let busiest = by_day
        .iter()
        .map(|(&d, &h)| (d, h))
        .max_by_key(|&(d, h)| (h, d));
    let first = rows
        .iter()
        .min_by_key(|r| local(r))
        .map(|r| (r.clone(), local(r)));

    let peak_hour = (summary.total.heard > 0).then(|| {
        (0..24u8)
            .max_by_key(|&h| {
                let w: u64 = (0..3)
                    .map(|i| summary.by_hour[(usize::from(h) + i) % 24].heard)
                    .sum();
                (w, std::cmp::Reverse(h))
            })
            .unwrap_or(0)
    });
    let peak_weekday = (summary.total.heard > 0).then(|| {
        (0..7u8)
            .max_by_key(|&d| {
                (
                    summary.by_weekday[usize::from(d)].heard,
                    std::cmp::Reverse(d),
                )
            })
            .unwrap_or(0)
    });

    View {
        ask,
        from,
        to,
        today,
        can_back: ask.period != Period::All && index.first_day.is_some_and(|d| d < from),
        nothing: index.is_empty(),
        total: summary.total,
        artists_played: summary.artists.iter().filter(|a| a.tally.plays > 0).count() as u32,
        new_songs: index.songs.values().filter(|s| fresh(s)).count() as u32,
        new_artists: index.artists.values().filter(|(s, _)| fresh(s)).count() as u32,
        first_new_artist,
        slots: slots(ask.period, from, to, today, &by_day),
        // From the record's first day when it started inside the period: a month that began
        // before the first play doesn't count the days nothing was recorded.
        days_so_far: (to.min(today + 1) - from.max(index.first_day.unwrap_or(from))).max(1),
        songs: tops(&summary.songs, MAX_SONGS),
        artists: tops(&summary.artists, MAX_TILES),
        albums: tops(&summary.albums, MAX_TILES),
        by_hour: summary.by_hour.map(|t| t.heard),
        by_weekday: summary.by_weekday.map(|t| t.heard),
        peak_hour,
        peak_weekday,
        streak,
        busiest,
        first,
        brought_in: index.brought_in,
        first_day: index.first_day,
    }
}

/// The longest run of consecutive days in `days`: its first day and length.
fn longest_run(days: &HashSet<i64>) -> Option<(i64, u32)> {
    let mut best: Option<(i64, u32)> = None;
    for &d in days {
        if days.contains(&(d - 1)) {
            continue;
        }
        let mut n = 1;
        while days.contains(&(d + i64::from(n))) {
            n += 1;
        }
        if best.is_none_or(|(b, bn)| (n, d) > (bn, b)) {
            best = Some((d, n));
        }
    }
    best
}

/// The period's bars: days for a week or month, months for a year, and for all time months,
/// or years past three of them.
fn slots(period: Period, from: i64, to: i64, today: i64, by_day: &HashMap<i64, u64>) -> Vec<Slot> {
    let mut starts: Vec<(i64, Unit)> = Vec::new();
    match period {
        Period::Week | Period::Month => starts.extend((from..to).map(|d| (d, Unit::Day))),
        Period::Year | Period::All => {
            let years = period == Period::All && civil(to - 1).0 - civil(from).0 >= 3;
            let (y, m, _) = civil(from);
            let mut d = if years {
                days_from_civil(y, 1, 1)
            } else {
                days_from_civil(y, m, 1)
            };
            while d < to {
                if years {
                    starts.push((d, Unit::Year));
                    d = days_from_civil(civil(d).0 + 1, 1, 1);
                } else {
                    starts.push((d, Unit::Month));
                    d = next_month(d);
                }
            }
        }
    }
    let ends: Vec<i64> = starts.iter().skip(1).map(|s| s.0).chain([to]).collect();
    starts
        .iter()
        .zip(ends)
        .map(|(&(day, unit), end)| Slot {
            day,
            unit,
            heard: by_day
                .iter()
                .filter(|(d, _)| (day..end).contains(d))
                .map(|(_, h)| h)
                .sum(),
            future: day > today,
        })
        .collect()
}

/// The song a line names, to play or open a menu on.
pub fn track(r: &PlayRecord) -> Track {
    Track {
        id: TrackId(r.id.clone()),
        title: r.title.clone(),
        artists: r
            .artists
            .iter()
            .map(|a| ArtistRef {
                id: a.id.clone().map(ArtistId),
                name: a.name.clone(),
            })
            .collect(),
        album: r.album.as_ref().map(|a| AlbumRef {
            id: AlbumId(a.id.clone()),
            title: a.title.clone(),
        }),
        duration: r.duration.map(|d| std::time::Duration::from_secs(d.into())),
        video_type: match r.kind {
            Kind::Song => VideoType::Song,
            Kind::MusicVideo => VideoType::MusicVideo,
            Kind::UserVideo => VideoType::UserVideo,
            Kind::Episode => VideoType::Episode,
            Kind::Other => VideoType::Other,
        },
        thumbnail: r.thumb.clone(),
        like: LikeStatus::Indifferent,
        counterpart: None,
    }
}

struct Cache {
    dir: PathBuf,
    index: Index,
    /// The current month's lines (a local month, read a day wider on each side).
    month: Option<((i64, i64), Vec<PlayRecord>)>,
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// `f` with the cache for `dir`, the index built first if it isn't.
fn with_cache<R>(dir: &Path, f: impl FnOnce(&mut Cache) -> R) -> R {
    let mut cache = CACHE.lock_or_recover();
    if cache.as_ref().is_none_or(|c| c.dir != dir) {
        *cache = Some(Cache {
            dir: dir.to_path_buf(),
            index: Index::of(&stats::load(dir, i64::MIN / 2, i64::MAX / 2)),
            month: None,
        });
    }
    f(cache.as_mut().expect("just set"))
}

/// The lines of local days `[from, to)`, oldest first.
fn period_rows(rows: Vec<PlayRecord>, from: i64, to: i64) -> Vec<PlayRecord> {
    rows.into_iter()
        .filter(|r| (from * DAY..to * DAY).contains(&local(r)))
        .collect()
}

/// The page's view of `ask` from the record in `dir`. Blocking: call it off the UI thread.
pub fn view(dir: &Path, ask: Ask, now: Now) -> View {
    with_cache(dir, |c| {
        let (from, to) = range(ask, now, c.index.first_day);
        let read = || stats::load(dir, (from - 1) * DAY, (to + 1) * DAY);
        let rows = if ask
            == (Ask {
                period: Period::Month,
                back: 0,
            }) {
            if c.month.as_ref().is_none_or(|(r, _)| *r != (from, to)) {
                c.month = Some(((from, to), read()));
            }
            period_rows(
                c.month.as_ref().map(|m| m.1.clone()).unwrap_or_default(),
                from,
                to,
            )
        } else {
            period_rows(read(), from, to)
        };
        compute(&rows, &c.index, ask, now)
    })
}

/// The view of `ask` over `all` the lines there are (the demo set's).
pub fn view_of(all: &[PlayRecord], ask: Ask, now: Now) -> View {
    let index = Index::of(all);
    let (from, to) = range(ask, now, index.first_day);
    let rows = period_rows(all.to_vec(), from, to);
    compute(&rows, &index, ask, now)
}

/// All-time plays and first play of a song, artist or album. Blocking (the first call reads
/// the whole record).
pub fn counts(dir: &Path, of: CountOf, key: &str) -> Option<Seen> {
    with_cache(dir, |c| c.index.get(of, key))
}

/// `counts`, if the index is built already; never blocks on the files.
pub fn counts_now(of: CountOf, key: &str) -> Option<Option<Seen>> {
    let cache = CACHE.try_lock().ok()?;
    cache.as_ref().map(|c| c.index.get(of, key))
}

/// The lines brought in from ListenBrainz, and the newest one's local time.
pub fn brought_in(dir: &Path) -> (u32, Option<i64>) {
    with_cache(dir, |c| (c.index.brought_in, c.index.brought_in_last))
}

/// Appends `rows` to the record, and to the cache when it's built.
pub fn save(dir: &Path, rows: &[PlayRecord]) -> std::io::Result<()> {
    let mut cache = CACHE.lock_or_recover();
    stats::append_all(dir, rows)?;
    if let Some(c) = cache.as_mut().filter(|c| c.dir == dir) {
        for r in rows {
            c.index.add(r);
            if let Some(((from, to), month)) = c.month.as_mut()
                && ((*from - 1) * DAY..(*to + 1) * DAY).contains(&r.start)
            {
                month.push(r.clone());
            }
        }
    }
    Ok(())
}

/// Removes the lines `drop` picks (all of them: `stats::clear`), and forgets the cache.
pub fn remove(dir: &Path, drop: Option<&dyn Fn(&PlayRecord) -> bool>) -> std::io::Result<()> {
    let mut cache = CACHE.lock_or_recover();
    *cache = None;
    match drop {
        None => stats::clear(dir),
        Some(f) => stats::retain(dir, f),
    }
}

/// A year and more of plays of `tracks`, for the demo snapshots: the same for the same day.
pub fn demo(tracks: &[Track], now: Now) -> Vec<PlayRecord> {
    let mut rows = Vec::new();
    if tracks.is_empty() {
        return rows;
    }
    let today = now.today();
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n.max(1)
    };
    for day in today - 420..=today {
        let weekend = (day + 3).rem_euclid(7) >= 5;
        let plays = 4 + next(if weekend { 22 } else { 14 }) + 4 * u64::from(day > today - 60);
        let mut at = day * DAY + 3600 * (7 + next(4) as i64 + if next(3) == 0 { 0 } else { 10 });
        for _ in 0..plays {
            // Earlier songs in the list come up more.
            let i = next(tracks.len() as u64).min(next(tracks.len() as u64)) as usize;
            let t = &tracks[i];
            let length = t.duration.map_or(200, |d| d.as_secs() as u32);
            let skipped = next(6) == 0;
            let heard = if skipped { 5 + next(20) as u32 } else { length };
            if at >= now.0 {
                break;
            }
            let mut r = PlayRecord {
                v: stats::VERSION,
                start: at,
                tz: 0,
                title: t.title.clone(),
                duration: Some(length),
                heard,
                end: if skipped {
                    stats::End::Next
                } else {
                    stats::End::Ended
                },
                thumb: t.thumbnail.clone(),
                id: t.id.0.clone(),
                ..PlayRecord::default()
            };
            r.artists = t
                .artists
                .iter()
                .map(|a| stats::Artist {
                    name: a.name.clone(),
                    id: a.id.as_ref().map(|i| i.0.clone()),
                })
                .collect();
            r.album = t.album.as_ref().map(|a| stats::Album {
                id: a.id.0.clone(),
                title: a.title.clone(),
            });
            rows.push(r);
            at += i64::from(heard) + 2;
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use featherplay_store::stats::Artist;

    fn row(id: &str, day: i64, hour: i64, heard: u32, artist: &str) -> PlayRecord {
        PlayRecord {
            v: stats::VERSION,
            start: day * DAY + hour * 3600,
            id: id.into(),
            title: id.into(),
            artists: vec![Artist {
                name: artist.into(),
                id: None,
            }],
            duration: Some(200),
            heard,
            ..PlayRecord::default()
        }
    }

    /// Weeks start on Monday; months and years step back across the year's turn.
    #[test]
    fn periods_step_back_through_the_calendar() {
        // Saturday 28 November 2026, noon.
        let now = Now(days_from_civil(2026, 11, 28) * DAY + 12 * 3600);
        let ask = |period, back| Ask { period, back };
        let d = days_from_civil;
        assert_eq!(
            range(ask(Period::Week, 0), now, None),
            (d(2026, 11, 23), d(2026, 11, 30))
        );
        assert_eq!(
            range(ask(Period::Month, 11), now, None),
            (d(2025, 12, 1), d(2026, 1, 1))
        );
        assert_eq!(
            range(ask(Period::Year, 1), now, None),
            (d(2025, 1, 1), d(2026, 1, 1))
        );
        let first = Some(d(2026, 10, 3));
        assert_eq!(
            range(ask(Period::All, 0), now, first),
            (d(2026, 10, 3), d(2026, 11, 29))
        );
    }

    /// A record that began today averages over today, not over the whole month so far.
    #[test]
    fn the_daily_average_counts_from_the_records_first_day() {
        // Saturday 28 November 2026, noon; the first play is this morning.
        let today = days_from_civil(2026, 11, 28);
        let now = Now(today * DAY + 12 * 3600);
        let rows = [row("a", today, 9, 600, "A"), row("b", today, 10, 600, "B")];
        let ask = Ask {
            period: Period::Month,
            back: 0,
        };
        assert_eq!(view_of(&rows, ask, now).days_so_far, 1);
    }

    /// The figures, the new songs and artists, the run of days and the bars to come.
    #[test]
    fn a_month_counts_plays_new_songs_and_its_longest_run() {
        let nov = days_from_civil(2026, 11, 1);
        let now = Now((nov + 27) * DAY + 12 * 3600);
        let all = [
            row("old", nov - 40, 9, 200, "X"),
            row("old", nov + 2, 20, 200, "X"),
            row("new", nov + 3, 21, 200, "Y"),
            row("new", nov + 4, 21, 40, "Y"),
            row("skip", nov + 4, 22, 10, "Z"),
        ];
        let v = view_of(&all, Ask::default(), now);
        assert_eq!((v.from, v.to), (nov, nov + 30));
        assert_eq!(v.total.plays, 3);
        assert_eq!((v.new_songs, v.new_artists, v.artists_played), (1, 1, 2));
        assert_eq!(v.first_new_artist.as_ref().map(|a| a.0.as_str()), Some("Y"));
        assert_eq!(v.streak, Some((nov + 2, 3)));
        assert_eq!(
            v.songs
                .iter()
                .map(|t| t.record.id.as_str())
                .collect::<Vec<_>>(),
            ["new", "old"]
        );
        assert_eq!(v.slots.len(), 30);
        assert_eq!(v.slots[4].heard, 50);
        assert!(v.slots[28].future && !v.slots[27].future);
        assert!(v.can_back && !v.can_forward());
        assert_eq!(v.peak_hour, Some(20));
    }

    /// All time over three years and more is one bar a year.
    #[test]
    fn all_time_past_three_years_is_years() {
        let now = Now(days_from_civil(2026, 11, 28) * DAY);
        let all = [row("a", days_from_civil(2022, 6, 1), 9, 200, "X")];
        let v = view_of(
            &all,
            Ask {
                period: Period::All,
                back: 0,
            },
            now,
        );
        assert_eq!(v.slots.len(), 5);
        assert!(v.slots.iter().all(|s| s.unit == Unit::Year));
        assert_eq!(v.slots[0].heard, 200);
    }
}
