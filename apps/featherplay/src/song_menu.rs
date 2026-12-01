//! The song menu (ui/song_menu.slint): Play next, Add to queue, Like or Dislike, Add to
//! playlist, Start radio. Rows open it from Slint with the row's `TrackRow`; the actions
//! need the full `Track`, so pages hand their loaded tracks to `remember` first.
//!
//! Likes from the menu and from the hearts in the rows go through `set_like`, which sends one
//! `Action::Rate` and flips the heart on every page's rows at once.
//!
//! A song row or card the pointer rests on (`RowHover`) sends `Action::Prefetch` with its
//! remembered track, so the controller resolves it before the click.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use featherplay_core::model::{LikeStatus, PlaylistId, Track, TrackId};
use featherplay_core::tr;
use slint::{ComponentHandle, Model};

use crate::app::Ctx;
use crate::controller::Action;
use crate::pages::{self, content};
use crate::router::Page;
use crate::toast;
use crate::ui::{
    AlbumData, ArtistData, HistoryData, HomeData, LibraryData, Player, PlaylistData, RowHover,
    SearchData, SongMenu, Theme,
};

/// Tracks remembered for the menu; the map starts over past this.
const KNOWN_CAP: usize = 20_000;

thread_local! {
    static KNOWN: RefCell<HashMap<String, Track>> = RefCell::new(HashMap::new());
}

/// Lets the menu find these tracks by id: one copy of each, none of a track remembered as
/// it is (a page shown again).
pub fn remember<'a>(tracks: impl IntoIterator<Item = &'a Track>) {
    let tracks = tracks.into_iter();
    KNOWN.with(|k| {
        let mut k = k.borrow_mut();
        let (least, most) = tracks.size_hint();
        if k.len() + most.unwrap_or(least) > KNOWN_CAP {
            k.clear();
            k.shrink_to_fit();
        }
        for t in tracks {
            match k.get_mut(t.id.0.as_str()) {
                Some(known) if known == t => {}
                Some(known) => known.clone_from(t),
                None => {
                    if k.len() >= KNOWN_CAP {
                        k.clear();
                        k.shrink_to_fit();
                    }
                    k.insert(t.id.0.clone(), t.clone());
                }
            }
        }
    });
}

/// A remembered track, by id.
pub fn find(id: &str) -> Option<Track> {
    KNOWN.with(|k| k.borrow().get(id).cloned())
}

/// A rating made here, for the remembered track: its rows and the pages shown again from
/// what they showed (`pages::ahead`) read it.
pub fn remember_rating(id: &TrackId, status: LikeStatus) {
    KNOWN.with(|k| {
        if let Some(t) = k.borrow_mut().get_mut(&id.0) {
            t.like = status;
        }
    });
}

/// A remembered track's rating, with the likes made since it was loaded.
pub fn like_of(id: &TrackId) -> Option<LikeStatus> {
    KNOWN.with(|k| k.borrow().get(&id.0).map(|t| t.like))
}

pub fn init(ctx: &Rc<Ctx>) {
    let Some(ui) = ctx.window() else { return };
    let c = ctx.clone();
    ui.global::<RowHover>().on_rested(move |id| {
        let track = find(&id);
        c.send(Action::WakeOutput);
        c.send(Action::Prefetch {
            id: TrackId(id.into()),
            track,
        });
    });
    let menu = ui.global::<SongMenu>();

    let c = ctx.clone();
    menu.on_opened(move |id| {
        let Some(ui) = c.window() else { return };
        let menu = ui.global::<SongMenu>();
        // Album rows carry no per-row cover; inject the album's header cover when opened from it.
        let mut row = menu.get_track();
        if row.cover.size().width == 0
            && matches!(c.current_page(), Page::Album { .. })
            && crate::pages::album::has_track(id.as_str())
        {
            let cover = ui.global::<AlbumData>().get_cover();
            if cover.size().width > 0 {
                row.cover = cover;
                menu.invoke_show(
                    row,
                    menu.get_anchor_x(),
                    menu.get_anchor_y(),
                    menu.get_anchor_top(),
                );
                return;
            }
        }
        // The library playlists the sidebar knows, without Liked songs; reuses loaded covers from
        // `SidebarData.items` and lazily decodes any missing ones only when the menu opens.
        menu.set_signed_in(!c.signed_out());
        menu.set_playlists(crate::sidebar::playlists_for_menu(&c));
        menu.set_named(id.starts_with(featherplay_controller::stats::import::NAMED));
        crate::pages::stats::menu_line(&c, id.to_string());
    });

    let c = ctx.clone();
    menu.on_play_next(move |id| match find(&id) {
        Some(t) => {
            c.toast(&tr!("Playing next: {}", t.display_title()));
            c.send(Action::PlayNext(t));
        }
        None => log!("play next: unknown track {id}"),
    });
    let c = ctx.clone();
    menu.on_add_to_queue(move |id| match find(&id) {
        Some(t) => {
            c.toast(&tr!("Added to queue: {}", t.display_title()));
            c.send(Action::AddToQueue(t));
        }
        None => log!("add to queue: unknown track {id}"),
    });
    let c = ctx.clone();
    menu.on_like(move |id, liked| set_like(&c, &TrackId(id.into()), liked));
    let c = ctx.clone();
    menu.on_dislike(move |id| {
        if !c.needs_account(tr!("Sign in to rate songs")) {
            rate(&c, &TrackId(id.into()), LikeStatus::Dislike);
        }
    });
    let c = ctx.clone();
    menu.on_add_signed_out(move || {
        c.needs_account(tr!("Sign in to add songs to your playlists"));
    });
    let c = ctx.clone();
    menu.on_add_to_playlist(move |track, playlist| {
        let name = c.window().and_then(|ui| {
            let playlists = ui.global::<SongMenu>().get_playlists();
            playlists
                .iter()
                .find(|p| p.id == playlist)
                .map(|p| p.title.to_string())
        });
        let id = PlaylistId(playlist.to_string());
        crate::pages::ahead::forget_playlist(&id);
        c.send(Action::AddToPlaylist {
            playlist: id.clone(),
            tracks: vec![TrackId(track.into())],
        });
        if let Some(name) = name {
            toast::show_with(&c, &tr!("Saved to {}", name), tr!("View"), move |c| {
                c.navigate(Page::Playlist { id: id.clone() })
            });
        }
    });
    let c = ctx.clone();
    menu.on_start_radio(move |id| c.send(Action::Radio(TrackId(id.into()))));
    let c = ctx.clone();
    menu.on_search_named(move |id| {
        if let Some(t) = find(&id) {
            c.navigate(Page::Search {
                query: format!("{} {}", crate::ui_bridge::artist_names(&t.artists), t.title),
            });
        }
    });
}

/// Likes (`true`) or removes the like of a track.
pub fn set_like(ctx: &Ctx, id: &TrackId, liked: bool) {
    if ctx.needs_account(tr!("Sign in to like songs")) {
        return;
    }
    let status = if liked {
        LikeStatus::Like
    } else {
        LikeStatus::Indifferent
    };
    rate(ctx, id, status);
    ctx.toast(if liked {
        tr!("Added to Liked songs")
    } else {
        tr!("Removed from Liked songs")
    });
}

/// One write to the account; the hearts flip at once on every page and in the bar (the
/// controller's state puts the bar back if the write fails).
pub fn rate(ctx: &Ctx, id: &TrackId, status: LikeStatus) {
    ctx.send(Action::Rate(id.clone(), status));
    show_rating(ctx, id, status);
}

/// Shows a rating everywhere the track is: the hearts on every page's rows and in the bar,
/// and the remembered track. `rate` sends the write first; the album menu's job, after its
/// own write went through.
pub fn show_rating(ctx: &Ctx, id: &TrackId, status: LikeStatus) {
    remember_rating(id, status);
    let Some(ui) = ctx.window() else { return };
    let liked = status == LikeStatus::Like;
    pages::album::set_liked(&ui.global::<AlbumData>().get_tracks(), &id.0, liked);
    pages::playlist::set_liked(&ui.global::<PlaylistData>().get_tracks(), &id.0, liked);
    pages::library::set_liked(&ui.global::<LibraryData>().get_liked(), &id.0, liked);
    pages::history::set_liked(&ui.global::<HistoryData>().get_tracks(), &id.0, liked);
    pages::search::set_liked(&ui.global::<SearchData>().get_songs(), &id.0, liked);
    let artist = ui.global::<ArtistData>();
    pages::artist::set_liked(&artist.get_top_songs(), &artist.get_videos(), &id.0, liked);
    content::set_liked(&ui.global::<HomeData>().get_next(), &id.0, liked);
    // Home's band: its heart, on a fresh start (resuming it follows the bar's).
    let home = ui.global::<HomeData>();
    let mut band = home.get_track();
    if band.id.as_str() == id.0 && band.liked != liked {
        band.liked = liked;
        home.set_track(band);
    }
    let player = ui.global::<Player>();
    if player.get_track_id().as_str() == id.0 {
        player.set_liked(liked);
        player.set_disliked(status == LikeStatus::Dislike);
    }
}

/// `--snapshot album-menu`: opens the menu on the album's third track where its ⋯ opens it
/// (ui/pages/album.slint: 8 px in from the row's bottom right; without the Up next panel),
/// so the menu flips to the left of the anchor.
pub fn show_for_snapshot(ctx: &Ctx) {
    let Some(ui) = ctx.window() else { return };
    let Some(row) = ui.global::<AlbumData>().get_tracks().row_data(2) else {
        return;
    };
    let size = ui.window().size().to_logical(ui.window().scale_factor());
    let t = ui.global::<Theme>();
    let side = if size.width >= t.get_wide_min() {
        t.get_sidebar_w()
    } else {
        t.get_rail_w()
    };
    let cover_h = if size.width - side >= 900.0 {
        232.0
    } else {
        200.0
    };
    // The album page runs up under the top bar, so its header (`header-h`) starts below it,
    // in window coordinates as in the page's.
    let header_h = t.get_top_bar_h() + t.get_page_top() + cover_h + t.get_s6();
    let x = size.width - t.get_page_pad();
    let top = header_h + 2.0 * t.get_track_row_h();
    let y = top + t.get_track_row_h() - 8.0;
    ui.global::<SongMenu>().invoke_show(row, x, y, top);
}

#[cfg(test)]
mod tests {
    use featherplay_core::model::VideoType;

    use super::*;

    fn track(id: &str, title: &str) -> Track {
        Track {
            id: TrackId(id.into()),
            title: title.into(),
            artists: Vec::new(),
            album: None,
            duration: None,
            video_type: VideoType::Song,
            thumbnail: None,
            like: LikeStatus::Indifferent,
            counterpart: None,
        }
    }

    #[test]
    fn remembered_again_the_newest_wins() {
        let a = track("a", "A");
        remember([&a, &track("b", "B")]);
        remember(std::slice::from_ref(&a));
        assert_eq!(find("a"), Some(a));
        // A rating made here holds until the track is remembered as loaded again.
        remember_rating(&TrackId("b".into()), LikeStatus::Like);
        assert_eq!(like_of(&TrackId("b".into())), Some(LikeStatus::Like));
        remember(&[track("b", "B, retitled")]);
        assert_eq!(
            find("b").map(|t| (t.title, t.like)),
            Some(("B, retitled".into(), LikeStatus::Indifferent))
        );
    }
}
