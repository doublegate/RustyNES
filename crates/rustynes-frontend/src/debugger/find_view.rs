// SPDX-License-Identifier: GPL-3.0-or-later
//! The "Find my character" part of the Ghost Race window (v3.8.2, ADR 0058).
//!
//! A game nobody made a ghost map for shows no ghost, because nothing says which
//! sprites are the player. Here the player can have a recording searched for them, and
//! is asked about what was found. It draws the [`FindView`] the app pushes and
//! returns one [`FindRequest`]; the app (`app/find_ops.rs`) does the rest.
//!
//! The question comes before anything is drawn in a race or saved, and says no more
//! than is known: the pictures are of the recording, and the outline is around
//! what the ghost would show.

use std::sync::Arc;

use super::mark_view;
pub use super::mark_view::{MarkRequest, MarkView};
use crate::race::find::Picture;

/// What the player asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindRequest {
    /// Search a recording for the character.
    Start,
    /// The outlined character is the player's.
    Yes,
    /// It is not: show another.
    No,
    /// Stop the search, or leave the question unanswered.
    Cancel,
    /// The ghost of a confirmed answer is somebody else after all.
    NotMe,
    /// Something for "Mark my character".
    Mark(MarkRequest),
}

/// Where the search is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FindView {
    /// There is nothing to say.
    #[default]
    Hidden,
    /// It is not offered: the player has a ghost map of their own for this game.
    OwnMap,
    /// It can be started.
    Offer {
        /// Why not just now.
        blocked: Option<&'static str>,
        /// The game has a confirmed character already.
        more: bool,
    },
    /// It is going on, and this much is done, 0 to 1.
    Searching(f32),
    /// The recording is being played for the player to mark themselves in, and this much
    /// is done; or, with `None`, what they marked is being worked out.
    Preparing(Option<f32>),
    /// The player is asked where they are in a frame.
    Marking(MarkView),
    /// The player is asked about one.
    Asking {
        /// Frames of the recording.
        pictures: Vec<Picture>,
        /// There is another to show after a "no".
        more: bool,
        /// Something has been confirmed already.
        saved: bool,
        /// It comes of the player's own clicks.
        marked: Option<Marked>,
    },
}

/// What is said of an answer that the player's clicks led to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Marked {
    /// In how much of the recording there would be a ghost, in percent.
    pub shown: u8,
    /// It takes the place of the answer the game has.
    pub replaces: bool,
    /// Another frame can be asked about after a no.
    pub more: bool,
}

impl FindView {
    /// A search or a question is on, and not only offered.
    pub(super) const fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Searching(_) | Self::Preparing(_) | Self::Marking(_) | Self::Asking { .. }
        )
    }

    /// The window has to look again without anything else happening.
    pub(super) const fn is_moving(&self) -> bool {
        matches!(self, Self::Searching(_) | Self::Preparing(_))
    }
}

/// The pictures on show, as textures.
#[derive(Default)]
pub(crate) struct FindPanel {
    /// Whose textures they are. The window popped out is drawn by another egui context,
    /// which does not have those of the first.
    home: Option<Arc<egui::mutex::RwLock<egui::epaint::TextureManager>>>,
    /// Each with the pixels it was made of. Which box belongs on it is not kept here: two
    /// candidates are mostly seen in the same frames, and only the view knows which of
    /// them the player is asked about.
    shown: Vec<(Arc<[u8]>, egui::TextureHandle)>,
    cross: mark_view::Cross,
}

impl std::fmt::Debug for FindPanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FindPanel({} pictures)", self.shown.len())
    }
}

const SIZE: [usize; 2] = [256, 240];
/// Sharp when larger than they are, and with no line left out when smaller.
const SHOWN: egui::TextureOptions = egui::TextureOptions {
    minification: egui::TextureFilter::Linear,
    ..egui::TextureOptions::NEAREST
};
/// The light line of the outline.
pub(super) const LIGHT: egui::Color32 = egui::Color32::from_rgb(255, 230, 0);
/// Left free at the right-hand edge, for the frames and the scroll bar.
const EDGE: f32 = 22.0;
/// Less room across than this shows one picture in a row and not two.
const NARROW: f32 = 220.0;

impl FindPanel {
    /// Let the pictures go: nothing shows them. With them goes the hold on the context
    /// they were made in. v3.8.3: also when the Ghost Race window is closed over a
    /// question; they were held until it was opened again.
    pub(crate) fn drop_pictures(&mut self) {
        self.home = None;
        self.shown = Vec::new();
    }

    /// Upload `pictures` if they are not the ones on show, and drop those that are not
    /// any more.
    fn follow(&mut self, ctx: &egui::Context, pictures: &[&Picture]) {
        let home = ctx.tex_manager();
        let same = self.home.as_ref().is_some_and(|h| Arc::ptr_eq(h, &home))
            && self.shown.len() == pictures.len()
            && (self.shown.iter().zip(pictures)).all(|(s, p)| Arc::ptr_eq(&s.0, &p.rgb));
        if same {
            return;
        }
        self.home = Some(home);
        let upload = |p: &&Picture| {
            let image = egui::ColorImage::from_rgb(SIZE, &p.rgb);
            (Arc::clone(&p.rgb), ctx.load_texture("find", image, SHOWN))
        };
        self.shown = pictures.iter().map(upload).collect();
    }

    /// Draw the part. `hz` is for the times under the pictures.
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        view: &FindView,
        hz: f64,
    ) -> Option<FindRequest> {
        let mut ask = None;
        match view {
            FindView::Hidden => {}
            FindView::OwnMap => {
                ui.weak(crate::t!(MarkOwnMap));
            }
            FindView::Offer { blocked, more } => {
                ui.horizontal_wrapped(|ui| {
                    let text = if *more {
                        "Look for another character"
                    } else {
                        "Find my character"
                    };
                    let start = ui
                        .add_enabled(blocked.is_none(), egui::Button::new(text))
                        .on_hover_text(
                            "Searches a recording of this game for the character you play, and \
                             shows you what it finds. It can take a minute or two. You can go on \
                             playing.",
                        );
                    if start.clicked() {
                        ask = Some(FindRequest::Start);
                    }
                    let mark = ui
                        .add_enabled(blocked.is_none(), egui::Button::new(crate::t!(MarkStart)))
                        .on_hover_text(crate::t!(MarkStartHint));
                    if mark.clicked() {
                        ask = Some(FindRequest::Mark(MarkRequest::Start));
                    }
                    if let Some(why) = blocked {
                        ui.weak(*why);
                    }
                });
            }
            FindView::Searching(done) => {
                ui.label("Looking for your character in the recording. You can go on playing.");
                ui.add(egui::ProgressBar::new(*done).show_percentage());
                if ui.button("Cancel").clicked() {
                    ask = Some(FindRequest::Cancel);
                }
            }
            FindView::Preparing(done) => {
                match done {
                    Some(done) => {
                        ui.label(crate::t!(MarkPreparing));
                        ui.add(egui::ProgressBar::new(*done).show_percentage());
                    }
                    None => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(crate::t!(MarkSolving));
                        });
                    }
                }
                if ui.button(crate::t!(ButtonCancel)).clicked() {
                    ask = Some(FindRequest::Cancel);
                }
            }
            FindView::Marking(mark) => {
                let whole = mark.picture.rgb.len() == SIZE[0] * SIZE[1] * 3;
                let pictures = whole.then_some(&mark.picture);
                self.follow(ui.ctx(), pictures.as_slice());
                let shown = self.shown.first().map(|(_, t)| t.id());
                ui.group(|ui| {
                    ui.set_max_width(room(ui));
                    ask = mark_view::show(ui, mark, shown, &mut self.cross, hz);
                });
            }
            FindView::Asking {
                pictures,
                more,
                saved,
                marked,
            } => {
                let whole = |p: &&Picture| p.rgb.len() == SIZE[0] * SIZE[1] * 3;
                let pictures: Vec<&Picture> = pictures.iter().filter(whole).collect();
                self.follow(ui.ctx(), &pictures);
                ui.group(|ui| {
                    ui.set_max_width(room(ui));
                    ui.strong(if *saved {
                        crate::t!(FindYouToo)
                    } else {
                        crate::t!(FindYou)
                    });
                    ui.label(crate::t!(FindWouldShow));
                    if let Some(marked) = marked {
                        ui.label(crate::tf!(MarkShown, marked.shown));
                        if marked.replaces {
                            let color = ui.visuals().warn_fg_color;
                            ui.colored_label(color, crate::t!(MarkReplaces));
                        }
                    }
                    let words = Words::of(*more, *saved, *marked);
                    // Under the pictures, except where they are a tall column that would
                    // push the answers out of sight.
                    let is_narrow = ui.available_width() < NARROW;
                    if is_narrow {
                        ask = answers(ui, &words);
                    }
                    self.pictures(ui, &pictures, hz);
                    if !is_narrow {
                        ask = answers(ui, &words);
                    }
                });
            }
        }
        if !matches!(view, FindView::Asking { .. } | FindView::Marking(_)) {
            self.drop_pictures();
        }
        ask
    }

    /// Two by two, or one under the other where the window is too narrow for that.
    fn pictures(&self, ui: &mut egui::Ui, pictures: &[&Picture], hz: f64) {
        let gap = ui.spacing().item_spacing.x;
        let room = ui.available_width();
        let columns = if room < NARROW { 1 } else { 2 };
        #[allow(clippy::cast_precision_loss)] // one or two
        let across = ((room - gap * (columns - 1) as f32) / columns as f32).clamp(64.0, 384.0);
        let size = egui::vec2(across, across * 240.0 / 256.0);
        let shown: Vec<_> = self.shown.iter().zip(pictures).collect();
        for row in shown.chunks(columns) {
            ui.horizontal(|ui| {
                for ((_, texture), p) in row {
                    #[allow(clippy::cast_precision_loss)] // under a minute or two
                    let at = p.frame as f64 / hz;
                    let when = format!("{}:{:02}", at as u64 / 60, at as u64 % 60);
                    let image = egui::Image::new((texture.id(), size))
                        .alt_text(format!("The recording at {when}, one character outlined"));
                    let place = ui.add(image).on_hover_text(when).rect;
                    outline(&ui.painter_at(place), place, p.outline);
                }
            });
        }
    }
}

/// How much room there is across. A window popped out scrolls sideways and does not grow
/// narrower by itself: a question keeps to what is on show.
fn room(ui: &egui::Ui) -> f32 {
    let edge = ui.ctx().content_rect().right() - EDGE;
    let room = (edge - ui.max_rect().left()).max(100.0);
    room.min(ui.available_width())
}

/// What the three answers are called.
struct Words {
    yes: &'static str,
    no: &'static str,
    leave: &'static str,
}

impl Words {
    fn of(more: bool, saved: bool, marked: Option<Marked>) -> Self {
        if let Some(marked) = marked {
            return Self {
                yes: crate::t!(RaceMapInstall),
                no: if marked.more {
                    crate::t!(MarkAnother)
                } else {
                    crate::t!(FindNo)
                },
                leave: crate::t!(ButtonCancel),
            };
        }
        Self {
            yes: crate::t!(FindYes),
            no: if more {
                crate::t!(FindAnother)
            } else {
                crate::t!(FindNo)
            },
            leave: if saved {
                crate::t!(FindDone)
            } else {
                crate::t!(ButtonCancel)
            },
        }
    }
}

/// The three things to say to the question.
///
/// They stay where they are from one question to the next, whatever they say: "Cancel"
/// must not come under the pointer of somebody who has just said no.
fn answers(ui: &mut egui::Ui, words: &Words) -> Option<FindRequest> {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widest = ui
        .painter()
        .layout_no_wrap(
            crate::t!(FindAnother).to_string(),
            font,
            egui::Color32::WHITE,
        )
        .size()
        .x
        + 2.0 * ui.spacing().button_padding.x;
    let mut ask = None;
    ui.horizontal_wrapped(|ui| {
        for (text, request) in [
            (words.yes, FindRequest::Yes),
            (words.no, FindRequest::No),
            (words.leave, FindRequest::Cancel),
        ] {
            let button = if request == FindRequest::No {
                egui::Button::new(text).min_size(egui::vec2(widest, 0.0))
            } else {
                egui::Button::new(text)
            };
            if ui.add(button).clicked() {
                ask = Some(request);
            }
        }
    });
    ask
}

/// A light line inside a dark one, to be seen on any picture and without its colour.
fn outline(painter: &egui::Painter, place: egui::Rect, of: [i32; 4]) {
    let scale = place.width() / 256.0;
    #[allow(clippy::cast_precision_loss)] // screen coordinates
    let at = |x: i32, y: i32| place.min + egui::vec2(x as f32, y as f32) * scale;
    let around = egui::Rect::from_min_max(at(of[0], of[1]), at(of[2], of[3]));
    for (by, width, color) in [(2.0, 5.0, egui::Color32::BLACK), (2.0, 2.0, LIGHT)] {
        painter.rect_stroke(
            around.expand(by),
            0.0,
            egui::Stroke::new(width, color),
            egui::StrokeKind::Middle,
        );
    }
}

/// The part of the window by itself, for tests that ask what is on show.
#[cfg(test)]
pub(crate) mod headless {
    use super::*;

    /// An egui context and the part drawn in it. Popping the window out changes the
    /// first and not the second.
    #[derive(Default)]
    pub struct Window {
        pub ctx: egui::Context,
        pub panel: FindPanel,
    }

    impl Window {
        /// Draw `view` once, 420 wide, with `key` pressed. Returns what was asked for and
        /// the boxes outlined on the pictures, in the pictures' own pixels.
        pub fn draw(
            &mut self,
            view: &FindView,
            key: Option<egui::Key>,
        ) -> (Option<FindRequest>, Vec<[i32; 4]>) {
            let press = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            let size = egui::vec2(420.0, 900.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events: key.map(press).into_iter().collect(),
                ..Default::default()
            };
            let (panel, mut ask) = (&mut self.panel, None);
            let mut out = self
                .ctx
                .run_ui(input, |ui| ask = panel.show(ui, view, 60.0));
            out.textures_delta.clear();
            let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
            stack.reverse();
            let (mut place, mut boxes) = (None, Vec::new());
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Vec(v) => stack.extend(v.into_iter().rev()),
                    egui::Shape::Rect(r) if r.brush.is_some() => place = Some(r.rect),
                    egui::Shape::Rect(r) if r.stroke.color == LIGHT => {
                        let on: egui::Rect = place.expect("on a picture");
                        let scale = 256.0 / on.width();
                        let around = r.rect.shrink(2.0);
                        let (a, b) = (around.min - on.min, around.max - on.min);
                        boxes.push([a.x, a.y, b.x, b.y].map(|v| (v * scale).round() as i32));
                    }
                    _ => {}
                }
            }
            (ask, boxes)
        }

        /// Answer `view` with the `n`th of its buttons, by keyboard alone, and return the
        /// request with the boxes that were on show when it was given.
        pub fn answer(
            &mut self,
            view: &FindView,
            n: usize,
        ) -> (Option<FindRequest>, Vec<[i32; 4]>) {
            self.ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
            self.draw(view, None);
            for _ in 0..n {
                self.draw(view, Some(egui::Key::Tab));
            }
            let (_, shown) = self.draw(view, None);
            (self.draw(view, Some(egui::Key::Enter)).0, shown)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asking(more: bool, saved: bool) -> FindView {
        let picture = |frame| Picture {
            frame,
            rgb: vec![40; 256 * 240 * 3].into(),
            outline: [100, 80, 116, 112],
        };
        FindView::Asking {
            pictures: [60, 660, 1260, 3630].map(picture).into(),
            more,
            saved,
            marked: None,
        }
    }

    /// One look at the part in a window `width` wide, with `key` pressed. Returns what
    /// was asked for, the text, and how wide it was drawn.
    fn look(
        ctx: &egui::Context,
        panel: &mut FindPanel,
        view: &FindView,
        width: f32,
        key: Option<egui::Key>,
    ) -> (Option<FindRequest>, String, f32) {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 900.0));
        let press = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let input = egui::RawInput {
            screen_rect: Some(screen),
            events: key.map(press).into_iter().collect(),
            ..Default::default()
        };
        let (mut ask, mut wide) = (None, 0.0);
        let mut out = ctx.run_ui(input, |ui| {
            ask = panel.show(ui, view, 60.0);
            wide = ui.min_rect().width();
        });
        out.textures_delta.clear();
        let mut text = String::new();
        let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
        while let Some(s) = stack.pop() {
            match s {
                egui::Shape::Text(t) => {
                    text.push_str(t.galley.text());
                    text.push('\n');
                }
                egui::Shape::Vec(v) => stack.extend(v),
                _ => {}
            }
        }
        (ask, text, wide)
    }

    fn text(view: &FindView) -> String {
        let ctx = egui::Context::default();
        look(&ctx, &mut FindPanel::default(), view, 420.0, None).1
    }

    #[test]
    fn each_step_says_where_it_is() {
        assert_eq!(text(&FindView::Hidden), "");
        let offer = |blocked, more| FindView::Offer { blocked, more };
        assert!(text(&offer(None, false)).contains("Find my character"));
        let t = text(&offer(Some("Record a run"), true));
        assert!(t.contains("another character") && t.contains("Record a run"));
        let t = text(&FindView::Searching(0.25));
        assert!(t.contains("25%") && t.contains("Cancel") && t.contains("go on playing"));
        let t = text(&asking(true, false));
        for want in [
            "Is this you?",
            "Yes, that's me",
            "No, show another",
            "Cancel",
        ] {
            assert!(t.contains(want), "{want:?} not in {t}");
        }
        let t = text(&asking(false, true));
        assert!(t.contains("Thank you. Is this you too?") && t.contains("Done"));
        assert!(!t.contains("show another"));
        // What the player's own clicks led to, and that they have a map of their own.
        let mut view = asking(true, false);
        let FindView::Asking { marked, .. } = &mut view else {
            unreachable!()
        };
        *marked = Some(Marked {
            shown: 41,
            replaces: true,
            more: true,
        });
        let t = text(&view);
        for want in [
            "in 41% of this recording",
            crate::t!(RaceMapInstall),
            crate::t!(MarkAnother),
            crate::t!(MarkReplaces),
        ] {
            assert!(t.contains(want), "{want:?} not in {t}");
        }
        // The button promises a frame only when there is one.
        let FindView::Asking {
            marked: Some(marked),
            ..
        } = &mut view
        else {
            unreachable!()
        };
        marked.more = false;
        assert!(!text(&view).contains(crate::t!(MarkAnother)));
        let t = text(&FindView::OwnMap);
        assert!(t.contains(crate::t!(RaceMapRemove)), "{t}");
        assert!(text(&offer(None, false)).contains(crate::t!(MarkStart)));
        assert!(text(&FindView::Preparing(Some(0.5))).contains("50%"));
        assert!(text(&FindView::Preparing(None)).contains("Working out"));
    }

    /// Every answer can be given with the keyboard alone, in the order it is read in;
    /// and Enter by itself, with nothing chosen, is not a yes.
    #[test]
    fn the_question_is_answered_with_the_keyboard() {
        let answer = |tabs: usize, view: &FindView| {
            let (ctx, mut panel) = (egui::Context::default(), FindPanel::default());
            let mut press = |key| look(&ctx, &mut panel, view, 420.0, key).0;
            press(None);
            for _ in 0..tabs {
                assert_eq!(press(Some(egui::Key::Tab)), None);
            }
            // The focus moves at the end of a pass.
            press(None);
            press(Some(egui::Key::Enter))
        };
        let view = asking(true, false);
        for (tabs, want) in [
            (0, None),
            (1, Some(FindRequest::Yes)),
            (2, Some(FindRequest::No)),
            (3, Some(FindRequest::Cancel)),
        ] {
            assert_eq!(answer(tabs, &view), want, "{tabs}");
        }
        assert_eq!(
            answer(1, &FindView::Searching(0.5)),
            Some(FindRequest::Cancel)
        );
        let offer = FindView::Offer {
            blocked: None,
            more: false,
        };
        assert_eq!(answer(1, &offer), Some(FindRequest::Start));
    }

    /// The pictures shrink with the window and never push it wider.
    #[test]
    fn the_question_fits_a_narrow_window() {
        for width in [150.0, 200.0, 260.0, 420.0, 900.0] {
            let (ctx, mut panel) = (egui::Context::default(), FindPanel::default());
            for _ in 0..3 {
                let (_, _, wide) = look(&ctx, &mut panel, &asking(true, false), width, None);
                assert!(wide <= width, "{wide} in {width}");
            }
        }
    }

    /// A picture that is not one is left out, with its outline and its time.
    #[test]
    fn a_broken_picture_is_left_out_whole() {
        let mut view = asking(true, false);
        let FindView::Asking { pictures, .. } = &mut view else {
            unreachable!()
        };
        pictures[1].rgb = vec![0; 5].into();
        let (ctx, mut panel) = (egui::Context::default(), FindPanel::default());
        look(&ctx, &mut panel, &view, 420.0, None);
        assert_eq!(panel.shown.len(), 3);
        let (_, boxes) = headless::Window::default().draw(&view, None);
        assert_eq!(boxes.len(), 3);
        let first = panel.shown[0].1.id();
        look(&ctx, &mut panel, &view, 420.0, None);
        assert_eq!(panel.shown[0].1.id(), first, "and not uploaded again");
    }

    /// The pictures of an answer are let go of with the question.
    #[test]
    fn the_textures_go_with_the_question() {
        let (ctx, mut panel) = (egui::Context::default(), FindPanel::default());
        let view = asking(true, false);
        look(&ctx, &mut panel, &view, 420.0, None);
        let first = panel.shown[0].1.id();
        look(&ctx, &mut panel, &view, 420.0, None);
        assert_eq!(
            (panel.shown.len(), panel.shown[0].1.id()),
            (4, first),
            "not uploaded again"
        );
        look(&ctx, &mut panel, &asking(true, false), 420.0, None);
        assert_ne!(panel.shown[0].1.id(), first, "other pictures");
        // Popped out, the window has another context, which has to be given them again.
        let other = egui::Context::default();
        let view = asking(true, false);
        look(&ctx, &mut panel, &view, 420.0, None);
        look(&other, &mut panel, &view, 420.0, None);
        let there = other.tex_manager();
        for (_, t) in &panel.shown {
            assert!(there.read().meta(t.id()).is_some(), "not in the new one");
        }
        assert_eq!(
            there.read().num_allocated(),
            ctx.tex_manager().read().num_allocated() + 4
        );
        look(&other, &mut panel, &FindView::Hidden, 420.0, None);
        assert_eq!(panel.shown.len(), 0);
        assert!(panel.home.is_none(), "nor is the window kept");
        // Closed, nothing of it is drawn, and the overlay says so.
        look(&other, &mut panel, &view, 420.0, None);
        panel.drop_pictures();
        assert!(panel.shown.is_empty() && panel.home.is_none());
        let overlay = include_str!("mod.rs");
        assert!(overlay.contains("} else {\n            self.race_ui.find.drop_pictures();"));
    }

    /// The last button is at the same place in the first question and the last.
    #[test]
    fn a_second_click_after_no_does_not_cancel() {
        let last = |more| {
            let mut window = headless::Window::default();
            window.answer(&asking(more, false), 3);
            let id = window.ctx.memory(egui::Memory::focused).expect("Cancel");
            window.ctx.read_response(id).expect("drawn").rect.left()
        };
        assert!((last(true) - last(false)).abs() < 0.5);
    }

    /// Two candidates are mostly seen in the same frames, so their pictures are the same
    /// buffers with another box. What is on show is always the box of the one asked
    /// about: after a "no", after a "yes" that leads to another, and in a window popped
    /// out in between.
    #[test]
    fn the_outline_is_of_the_one_asked_about() {
        let frames: Vec<Arc<[u8]>> = (0..4u8).map(|i| vec![i; 256 * 240 * 3].into()).collect();
        let of = |left: i32, saved| {
            let picture = |(i, rgb): (usize, &Arc<[u8]>)| Picture {
                frame: i * 60,
                rgb: Arc::clone(rgb),
                outline: [left, 100, left + 16, 116],
            };
            FindView::Asking {
                pictures: frames.iter().enumerate().map(picture).collect(),
                more: true,
                saved,
                marked: None,
            }
        };
        let mut window = headless::Window::default();
        let (_, shown) = window.draw(&of(20, false), None);
        assert_eq!(shown, [[20, 100, 36, 116]; 4]);
        let first = window.panel.shown[0].1.id();
        for (left, saved) in [(200, false), (60, true)] {
            let (_, shown) = window.draw(&of(left, saved), None);
            assert_eq!(shown, [[left, 100, left + 16, 116]; 4]);
        }
        assert_eq!(window.panel.shown[0].1.id(), first, "the pictures are kept");
        window.ctx = egui::Context::default();
        for left in [60, 120] {
            let (_, shown) = window.draw(&of(left, true), None);
            assert_eq!(shown, [[left, 100, left + 16, 116]; 4], "popped out");
        }
    }
}
