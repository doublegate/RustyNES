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
}

/// Where the search is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FindView {
    /// It is not offered: the player has a ghost map of their own for this game.
    #[default]
    Hidden,
    /// It can be started.
    Offer {
        /// Why not just now.
        blocked: Option<&'static str>,
        /// The game has a confirmed character already.
        more: bool,
    },
    /// It is going on, and this much is done, 0 to 1.
    Searching(f32),
    /// The player is asked about one.
    Asking {
        /// Frames of the recording.
        pictures: Vec<Picture>,
        /// There is another to show after a "no".
        more: bool,
        /// Something has been confirmed already.
        saved: bool,
    },
}

impl FindView {
    /// A search or a question is on, and not only offered.
    pub(super) const fn is_open(&self) -> bool {
        matches!(self, Self::Searching(_) | Self::Asking { .. })
    }

    /// The window has to look again without anything else happening.
    pub(super) const fn is_moving(&self) -> bool {
        matches!(self, Self::Searching(_))
    }
}

/// The pictures on show, as textures.
#[derive(Default)]
pub(super) struct FindPanel {
    /// Whose textures they are. The window popped out is drawn by another egui context,
    /// which does not have those of the first.
    home: Option<Arc<egui::mutex::RwLock<egui::epaint::TextureManager>>>,
    shown: Vec<(Picture, egui::TextureHandle)>,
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
/// Left free at the right-hand edge, for the frames and the scroll bar.
const EDGE: f32 = 22.0;
/// Less room across than this shows one picture in a row and not two.
const NARROW: f32 = 220.0;

impl FindPanel {
    /// Upload `pictures` if they are not the ones on show, and drop those that are not
    /// any more.
    fn follow(&mut self, ctx: &egui::Context, pictures: &[Picture]) {
        let home = ctx.tex_manager();
        let whole = |p: &&Picture| p.rgb.len() == SIZE[0] * SIZE[1] * 3;
        let pictures: Vec<&Picture> = pictures.iter().filter(whole).collect();
        let same = self.home.as_ref().is_some_and(|h| Arc::ptr_eq(h, &home))
            && self.shown.len() == pictures.len()
            && (self.shown.iter().zip(&pictures)).all(|(s, p)| Arc::ptr_eq(&s.0.rgb, &p.rgb));
        if same {
            return;
        }
        self.home = Some(home);
        let upload = |p: &Picture| {
            let image = egui::ColorImage::from_rgb(SIZE, &p.rgb);
            (p.clone(), ctx.load_texture("find", image, SHOWN))
        };
        self.shown = pictures.into_iter().map(upload).collect();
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
            FindView::Asking {
                pictures,
                more,
                saved,
            } => {
                self.follow(ui.ctx(), pictures);
                ui.group(|ui| {
                    // A window popped out scrolls sideways and does not grow narrower by
                    // itself: the question keeps to what is on show.
                    let edge = ui.ctx().content_rect().right() - EDGE;
                    let room = (edge - ui.max_rect().left()).max(100.0);
                    ui.set_max_width(room.min(ui.available_width()));
                    ui.strong(if *saved {
                        "Saved. Is this you too?"
                    } else {
                        "Is this you?"
                    });
                    ui.label("The ghost would show what is outlined in these frames.");
                    // Under the pictures, except where they are a tall column that would
                    // push the answers out of sight.
                    let is_narrow = ui.available_width() < NARROW;
                    if is_narrow {
                        ask = answers(ui, *more, *saved);
                    }
                    self.pictures(ui, hz);
                    if !is_narrow {
                        ask = answers(ui, *more, *saved);
                    }
                });
            }
        }
        if !matches!(view, FindView::Asking { .. }) {
            self.shown.clear();
        }
        ask
    }

    /// Two by two, or one under the other where the window is too narrow for that.
    fn pictures(&self, ui: &mut egui::Ui, hz: f64) {
        let gap = ui.spacing().item_spacing.x;
        let room = ui.available_width();
        let columns = if room < NARROW { 1 } else { 2 };
        #[allow(clippy::cast_precision_loss)] // one or two
        let across = ((room - gap * (columns - 1) as f32) / columns as f32).clamp(64.0, 384.0);
        let size = egui::vec2(across, across * 240.0 / 256.0);
        for row in self.shown.chunks(columns) {
            ui.horizontal(|ui| {
                for (p, texture) in row {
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

/// The three things to say to the question.
fn answers(ui: &mut egui::Ui, more: bool, saved: bool) -> Option<FindRequest> {
    let no = if more { "No, show another" } else { "No" };
    let leave = if saved { "Done" } else { "Cancel" };
    let mut ask = None;
    ui.horizontal_wrapped(|ui| {
        for (text, request) in [
            ("Yes, that's me", FindRequest::Yes),
            (no, FindRequest::No),
            (leave, FindRequest::Cancel),
        ] {
            if ui.button(text).clicked() {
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
    let light = egui::Color32::from_rgb(255, 230, 0);
    for (by, width, color) in [(2.0, 5.0, egui::Color32::BLACK), (2.0, 2.0, light)] {
        painter.rect_stroke(
            around.expand(by),
            0.0,
            egui::Stroke::new(width, color),
            egui::StrokeKind::Middle,
        );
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
        assert!(t.contains("Saved. Is this you too?") && t.contains("Done"));
        assert!(!t.contains("show another"));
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
        let shown = |p: &FindPanel| p.shown.iter().map(|(p, _)| p.frame).collect::<Vec<_>>();
        assert_eq!(shown(&panel), [60, 1260, 3630]);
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
    }
}
