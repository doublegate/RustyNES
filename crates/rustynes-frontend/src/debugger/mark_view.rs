// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame of a recording the player points at themselves in: "Mark my character"
//! (v3.8.2, ADR 0059), a part of [`super::find_view`].
//!
//! The picture is the recording's own, 256 by 240 pixels as the console made them. It is
//! not a copy of the game's window: no crop, aspect correction, filter or HD pack is in
//! it, so none can come between a click and the pixel it means (`pixel`).
//!
//! It works with the keyboard alone. The picture takes the focus like a button; then the
//! arrow keys move a cross over it (with Shift by one pixel), and Enter or the space bar
//! is the click.

use super::find_view::{FindRequest, LIGHT};
use crate::race::find::Picture;

/// What the player says to a frame, or asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkRequest {
    /// Begin: play a recording and show a frame of it.
    Start,
    /// The character is at this pixel of the frame, across and down.
    Here(u8, u8),
    /// The character is not on this frame.
    Absent,
    /// Show another frame.
    Skip,
    /// Take the last answer back.
    Back,
}

/// The frame the player is asked about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkView {
    /// It. Nothing is outlined.
    pub picture: Picture,
    /// Clicks there are, and how many there should be.
    pub clicks: (usize, usize),
    /// Why this frame, or why the last click was not taken; may be empty.
    pub note: String,
    /// There is an answer to take back.
    pub can_back: bool,
}

/// The widest the frame is shown: three times its size.
const WIDEST: f32 = 768.0;
/// How far an arrow key moves the cross.
const STEP: i32 = 8;

/// The cross that the arrow keys move. It is shown while the picture has the focus.
#[derive(Clone, Copy, Debug)]
pub(super) struct Cross(i32, i32);

impl Default for Cross {
    fn default() -> Self {
        Self(128, 120)
    }
}

/// The pixel of the console's picture at `at` on a screen where the picture fills `place`.
/// `None` beside it.
pub(super) fn pixel(place: egui::Rect, at: egui::Pos2) -> Option<(u8, u8)> {
    // A click on the far edge is one on the picture, and so on its last pixel.
    (place.is_positive() && place.contains(at)).then(|| {
        let by = (at - place.min) / place.size();
        let (x, y) = ((by.x * 256.0).min(255.0), (by.y * 240.0).min(239.0));
        (x as u8, y as u8)
    })
}

/// Draw the question about `view`, whose picture is the texture `shown`.
pub(super) fn show(
    ui: &mut egui::Ui,
    view: &MarkView,
    shown: Option<egui::TextureId>,
    cross: &mut Cross,
    hz: f64,
) -> Option<FindRequest> {
    let mut ask = None;
    ui.strong(crate::t!(MarkQuestion));
    if !view.note.is_empty() {
        ui.colored_label(ui.visuals().warn_fg_color, &view.note);
    }
    // Above the picture: a tall one would push the answers out of sight.
    ui.horizontal_wrapped(|ui| {
        let mut button = |ui: &mut egui::Ui, on: bool, text: &str, hint: &str, r: FindRequest| {
            let button = ui.add_enabled(on, egui::Button::new(text));
            if button.on_hover_text(hint).clicked() {
                ask = Some(r);
            }
        };
        let mark = FindRequest::Mark;
        for (on, text, hint, r) in [
            (
                true,
                crate::t!(MarkAbsent),
                crate::t!(MarkAbsentHint),
                mark(MarkRequest::Absent),
            ),
            (
                true,
                crate::t!(MarkSkip),
                crate::t!(MarkSkipHint),
                mark(MarkRequest::Skip),
            ),
            (
                view.can_back,
                crate::t!(MarkBack),
                crate::t!(MarkBackHint),
                mark(MarkRequest::Back),
            ),
            (
                true,
                crate::t!(ButtonCancel),
                crate::t!(MarkCancelHint),
                FindRequest::Cancel,
            ),
        ] {
            button(ui, on, text, hint, r);
        }
    });
    #[allow(clippy::cast_precision_loss)] // under a minute or two
    let at = view.picture.frame as f64 / hz;
    let when = format!("{}:{:02}", at as u64 / 60, at as u64 % 60);
    let (have, want) = view.clicks;
    ui.weak(crate::tf!(MarkProgress, have, want.max(have + 1), when));
    if let Some(texture) = shown {
        let here = frame(ui, texture, cross);
        ask = here
            .map(|(x, y)| FindRequest::Mark(MarkRequest::Here(x, y)))
            .or(ask);
    }
    ask
}

/// The picture, and the pixel that was clicked.
fn frame(ui: &mut egui::Ui, texture: egui::TextureId, cross: &mut Cross) -> Option<(u8, u8)> {
    let across = ui.available_width().clamp(64.0, WIDEST);
    let size = egui::vec2(across, across * 240.0 / 256.0);
    let image = egui::Image::new((texture, size))
        .alt_text(crate::t!(MarkPicture))
        .sense(egui::Sense::click());
    let r = ui.add(image).on_hover_cursor(egui::CursorIcon::Crosshair);
    let place = r.rect;
    let mut clicked = None;
    if r.has_focus() {
        // The arrows are the cross's while the picture has the focus; Tab leaves it.
        ui.memory_mut(|m| {
            m.set_focus_lock_filter(
                r.id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            );
        });
        ui.input(|i| {
            let step = if i.modifiers.shift { 1 } else { STEP };
            let by = |less, more| {
                let n = |key| i.num_presses(key) as i32;
                (n(more) - n(less)) * step
            };
            cross.0 = (cross.0 + by(egui::Key::ArrowLeft, egui::Key::ArrowRight)).clamp(0, 255);
            cross.1 = (cross.1 + by(egui::Key::ArrowUp, egui::Key::ArrowDown)).clamp(0, 239);
        });
        #[allow(clippy::cast_precision_loss)] // a pixel of the picture
        let at = place.min
            + egui::vec2(
                (cross.0 as f32 + 0.5) / 256.0 * place.width(),
                (cross.1 as f32 + 0.5) / 240.0 * place.height(),
            );
        let painter = ui.painter_at(place);
        painter.rect_stroke(
            place,
            0.0,
            egui::Stroke::new(3.0, LIGHT),
            egui::StrokeKind::Inside,
        );
        // A light line inside a dark one, as the outline of an answer.
        for (width, color) in [(5.0, egui::Color32::BLACK), (2.0, LIGHT)] {
            let stroke = egui::Stroke::new(width, color);
            painter.hline(at.x - 12.0..=at.x + 12.0, at.y, stroke);
            painter.vline(at.x, at.y - 12.0..=at.y + 12.0, stroke);
        }
        if r.clicked() && r.interact_pointer_pos().is_none() {
            // By Enter or the space bar.
            clicked = Some((cross.0 as u8, cross.1 as u8));
        }
    }
    if r.clicked()
        && let Some(at) = r.interact_pointer_pos()
    {
        clicked = pixel(place, at);
        if let Some((x, y)) = clicked {
            *cross = Cross(i32::from(x), i32::from(y));
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::super::find_view::{FindPanel, FindView};
    use super::*;

    fn view() -> FindView {
        FindView::Marking(MarkView {
            picture: Picture {
                frame: 754,
                rgb: vec![40; 256 * 240 * 3].into(),
                outline: [0; 4],
            },
            clicks: (1, 4),
            note: "why".into(),
            can_back: true,
        })
    }

    /// A window with the part in it, and what the player does there.
    struct Window {
        ctx: egui::Context,
        panel: FindPanel,
        size: egui::Vec2,
        /// Pixels of the screen in a point.
        scale: f32,
    }

    impl Window {
        fn new(width: f32, scale: f32) -> Self {
            Self {
                ctx: egui::Context::default(),
                panel: FindPanel::default(),
                size: egui::vec2(width, 1400.0),
                scale,
            }
        }

        /// One look with `events`: what is asked for, where the picture is, and the text.
        fn look(
            &mut self,
            events: Vec<egui::Event>,
        ) -> (Option<FindRequest>, Option<egui::Rect>, String) {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, self.size)),
                events,
                ..Default::default()
            };
            let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            viewport.native_pixels_per_point = Some(self.scale);
            let (panel, mut ask) = (&mut self.panel, None);
            let mut out = self
                .ctx
                .run_ui(input, |ui| ask = panel.show(ui, &view(), 60.0));
            out.textures_delta.clear();
            let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
            let (mut place, mut text) = (None, String::new());
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Vec(v) => stack.extend(v),
                    egui::Shape::Rect(r) if r.brush.is_some() => place = Some(r.rect),
                    egui::Shape::Text(t) => text.push_str(t.galley.text()),
                    _ => {}
                }
            }
            (ask, place, text)
        }

        fn click(&mut self, at: egui::Pos2) -> Option<FindRequest> {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.look(vec![egui::Event::PointerMoved(at)]);
            self.look(vec![button(true)]);
            self.look(vec![button(false)]).0
        }

        fn press(&mut self, key: egui::Key, shift: bool) -> Option<FindRequest> {
            let modifiers = egui::Modifiers {
                shift,
                ..Default::default()
            };
            let event = egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            };
            self.look(vec![egui::Event::ModifiersChanged(modifiers), event])
                .0
        }
    }

    const HERE: fn(u8, u8) -> Option<FindRequest> =
        |x, y| Some(FindRequest::Mark(MarkRequest::Here(x, y)));

    /// Every pixel of the console is the pixel that is clicked, however large the picture
    /// is and wherever it is; and beside it there is none.
    #[test]
    fn a_place_on_the_screen_is_a_pixel_of_the_console() {
        for across in [64.0, 199.5, 256.0, 333.3, 512.0, 768.0] {
            let min = egui::pos2(13.7, 401.2);
            let place = egui::Rect::from_min_size(min, egui::vec2(across, across * 0.9375));
            let at = |x: f32, y: f32| {
                min + egui::vec2(x / 256.0 * place.width(), y / 240.0 * place.height())
            };
            for x in 0..=255u8 {
                let y = (u16::from(x) * 239 / 255) as u8;
                let middle = at(f32::from(x) + 0.5, f32::from(y) + 0.5);
                assert_eq!(pixel(place, middle), Some((x, y)), "{across}");
            }
            // On the very edge it is still the last one.
            assert_eq!(pixel(place, place.max), Some((255, 239)));
            assert_eq!(pixel(place, place.min), Some((0, 0)));
            for (x, y) in [(-0.5, 5.0), (5.0, -0.5), (256.5, 5.0), (5.0, 240.5)] {
                assert_eq!(pixel(place, at(x, y)), None);
            }
        }
        assert_eq!(pixel(egui::Rect::ZERO, egui::Pos2::ZERO), None);
    }

    /// The same through the window, from a narrow one to a wide one and on screens of
    /// several densities: what is clicked is the pixel under the pointer.
    #[test]
    fn a_click_in_the_window_is_the_pixel_under_it() {
        for width in [150.0, 300.0, 420.0, 820.0, 1600.0] {
            for scale in [1.0, 1.25, 2.0] {
                let mut window = Window::new(width, scale);
                window.look(Vec::new());
                let (_, place, _) = window.look(Vec::new());
                let place = place.expect("a picture");
                assert!(place.right() <= width, "{place:?} in {width}");
                assert!(place.width() <= WIDEST);
                assert!((place.width() / place.height() - 256.0 / 240.0).abs() < 0.01);
                for (x, y) in [(0, 0), (130, 77), (255, 239)] {
                    let by = egui::vec2(
                        (f32::from(x) + 0.5) / 256.0 * place.width(),
                        (f32::from(y) + 0.5) / 240.0 * place.height(),
                    );
                    let asked = window.click(place.min + by);
                    assert_eq!(asked, HERE(x, y), "{width} at {scale}");
                }
            }
        }
    }

    /// Tab to the picture, arrows and Enter; the buttons come before it, in the order they
    /// are read. The arrows stay with the picture, and Tab leaves it.
    #[test]
    fn a_frame_is_answered_with_the_keyboard() {
        use egui::Key;
        let answer = |tabs: usize| {
            let mut window = Window::new(420.0, 1.0);
            window.look(Vec::new());
            for _ in 0..tabs {
                assert_eq!(window.press(Key::Tab, false), None);
            }
            window.look(Vec::new());
            window
        };
        for (tabs, want) in [
            (1, FindRequest::Mark(MarkRequest::Absent)),
            (2, FindRequest::Mark(MarkRequest::Skip)),
            (3, FindRequest::Mark(MarkRequest::Back)),
            (4, FindRequest::Cancel),
            (5, FindRequest::Mark(MarkRequest::Here(128, 120))),
        ] {
            assert_eq!(answer(tabs).press(Key::Enter, false), Some(want), "{tabs}");
        }
        let mut window = answer(5);
        for (key, shift) in [
            (Key::ArrowRight, false),
            (Key::ArrowRight, true),
            (Key::ArrowUp, false),
            (Key::ArrowLeft, true),
            (Key::ArrowLeft, true),
            (Key::ArrowDown, true),
        ] {
            assert_eq!(window.press(key, shift), None);
        }
        assert_eq!(window.press(Key::Space, false), HERE(135, 113));
        for _ in 0..40 {
            window.press(Key::ArrowLeft, false);
        }
        assert_eq!(window.press(Key::Enter, false), HERE(0, 113), "not past it");
        assert_eq!(answer(0).press(Key::Enter, false), None, "nothing chosen");
    }

    #[test]
    fn a_frame_says_what_is_wanted() {
        let (_, _, text) = Window::new(420.0, 1.0).look(Vec::new());
        for want in [
            crate::t!(MarkQuestion),
            "why",
            crate::t!(MarkAbsent),
            crate::t!(MarkSkip),
            crate::t!(MarkBack),
            "Click 1 done, 4 wanted. Recording at 0:12",
        ] {
            assert!(text.contains(want), "{want:?} not in {text}");
        }
    }
}
