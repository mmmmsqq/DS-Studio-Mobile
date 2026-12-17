//! The About section's licence pages: `LICENSE.txt`, `THIRD_PARTY_NOTICES.md` and `TRADEMARKS.md`, the repository's
//! files built into the app. Each opens in a floating dialog like What's New's: the file's name at the top, a
//! divider, then its text (one wrapped paragraph per non-empty line; `#` headings are dropped), scrollable with the
//! wheel or a drag, and a `Close` button at the end. `Close`, Escape or a tap outside closes it.

use std::sync::Arc;

use eframe::egui::{self, Align2, Area, Color32, Galley, Id, LayerId, Order, Rect, Sense, pos2, vec2};

use super::{AppCtx, Nav};
use crate::metrics::FontSize;
use crate::ui::anim;
use crate::ui::widgets::pressed;

/// One of the three documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doc {
    Licence,
    Notices,
    Trademarks,
}

impl Doc {
    /// The file's name, as the About section names it.
    pub fn title(self) -> &'static str {
        match self {
            Self::Licence => "LICENSE.txt",
            Self::Notices => "THIRD_PARTY_NOTICES.md",
            Self::Trademarks => "TRADEMARKS.md",
        }
    }

    /// The document, built into the app from the repository's file.
    pub fn text(self) -> &'static str {
        match self {
            Self::Licence => include_str!("../../../LICENSE.txt"),
            Self::Notices => include_str!("../../../THIRD_PARTY_NOTICES.md"),
            Self::Trademarks => include_str!("../../../TRADEMARKS.md"),
        }
    }
}

// Sizes in U.
const WIDTH: f32 = 16.0;
const SIDE_ROOM: f32 = 2.5;
const PAD: f32 = 0.8;
const RADIUS: f32 = 0.4;
const MARGIN_LANDSCAPE: f32 = 1.25;
const MARGIN_PORTRAIT: f32 = 0.5;
const GAP: f32 = 0.55;
const ITEM_GAP: f32 = 0.3;
const BUTTON_GAP: f32 = 0.85;
const BUTTON_H: f32 = 1.35;
const BUTTON_RADIUS: f32 = 0.25;
/// The border, in device pixels, and its mix of `text` into `menuFill`.
const BORDER_PX: f32 = 2.0;
const BORDER_TEXT: f32 = 0.45;
const BODY_ALPHA: f32 = 0.85;
const DIVIDER_ALPHA: f32 = 0.18;

/// What the dialog keeps while it shows: the document laid out for this width and how far it is scrolled.
#[derive(Default)]
pub struct State {
    doc: Option<Doc>,
    width: f32,
    paragraphs: Vec<Arc<Galley>>,
    scroll: f32,
}

/// `a` mixed into `b` by `t`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let ch = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

/// Shows `doc` over everything; returns `Nav::Close` once it closes.
pub fn show(state: &mut State, doc: Doc, ui: &mut egui::Ui, app: &mut AppCtx) -> Option<Nav> {
    let ctx = ui.ctx().clone();
    let (cx, screen) = (&app.cx, app.regions.screen);
    let (m, c) = (cx.m, &cx.theme.colors);
    let id = Id::new("licence");
    let outside = crate::ui::backdrop(&ctx, id).clicked();
    let dim = ctx.layer_painter(LayerId::new(Order::Middle, id.with("backdrop")));
    dim.rect_filled(
        screen,
        0.0,
        anim::dim(c.background.to_color32(), anim::DIM_ALPHA),
    );

    let font = m.font_id(FontSize::Pt10);
    let text = c.text.to_color32();
    let line_h = ctx.fonts_mut(|f| f.row_height(&font));
    let pad = m.round_px(m.u(PAD).max(line_h));
    let w = m
        .u(WIDTH)
        .min(screen.width() - m.u(SIDE_ROOM))
        .max(2.0 * pad);
    let inner_w = w - 2.0 * pad;
    if state.doc != Some(doc) || (state.width - inner_w).abs() > 0.5 {
        state.doc = Some(doc);
        state.width = inner_w;
        state.scroll = 0.0;
        state.paragraphs = (doc.text().lines())
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let color = if line.starts_with('#') {
                    text
                } else {
                    text.gamma_multiply(BODY_ALPHA)
                };
                let line = line.trim_start_matches('#').trim();
                ctx.fonts_mut(|f| f.layout(line.to_owned(), font.clone(), color, inner_w))
            })
            .collect();
    }
    let gap = m.u(ITEM_GAP);
    let body_h: f32 = (state.paragraphs.iter()).map(|p| p.size().y + gap).sum();
    let content_h =
        line_h + 2.0 * m.u(GAP) + 1.0 / m.ppp() + body_h + m.u(BUTTON_GAP) + m.u(BUTTON_H);
    let margin = m.u(if crate::metrics::is_portrait(screen) {
        MARGIN_PORTRAIT
    } else {
        MARGIN_LANDSCAPE
    });
    let h = (content_h + 2.0 * pad)
        .min(screen.height() - 2.0 * margin)
        .max(2.0 * pad);
    let rect = Rect::from_center_size(screen.center(), vec2(w, h));
    let view = rect.shrink(pad);
    let max_scroll = (content_h - view.height()).max(0.0);

    let mut close = outside || crate::keymap::pressed(&ctx, "close");
    Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(rect.min)
        .constrain(false)
        .fade_in(false)
        .show(&ctx, |ui| {
            ui.set_min_size(rect.size());
            // The layer's own painter: the area's first frame (its sizing pass) paints nothing through its `Ui`.
            let painter = ctx.layer_painter(ui.layer_id());
            let radius = m.u(RADIUS).min(rect.width().min(rect.height()) / 2.0);
            let fill = c.menu_fill.to_color32();
            let border = BORDER_PX / m.ppp();
            painter.rect_filled(rect.expand(border), radius + border, mix(fill, text, BORDER_TEXT));
            painter.rect_filled(rect, radius, fill);

            // Scrolling: the wheel over the dialog, or a drag on it.
            let drag = ui.interact(rect, id.with("scroll"), Sense::drag());
            let mut moved = drag.drag_delta().y;
            if ui.rect_contains_pointer(rect) {
                moved += ui.input(|i| i.smooth_scroll_delta.y);
            }
            state.scroll = (state.scroll - moved).clamp(0.0, max_scroll);

            let clipped = painter.with_clip_rect(view);
            let mut y = view.top() - state.scroll;
            let (left, right) = (view.left(), view.right());
            clipped.text(
                pos2(left, y),
                Align2::LEFT_TOP,
                doc.title(),
                font.clone(),
                text,
            );
            y += line_h + m.u(GAP);
            let divider = Rect::from_x_y_ranges(left..=right, y..=y + 1.0 / m.ppp());
            clipped.rect_filled(divider, 0.0, text.gamma_multiply(DIVIDER_ALPHA));
            y += 1.0 / m.ppp() + m.u(GAP);
            for paragraph in &state.paragraphs {
                let h = paragraph.size().y;
                // Only the paragraphs in view are painted: the notices run to hundreds of lines.
                if y + h > view.top() && y < view.bottom() {
                    clipped.galley(pos2(left, y), paragraph.clone(), text);
                }
                y += h + gap;
            }
            y += m.u(BUTTON_GAP);
            let button = Rect::from_x_y_ranges(left..=right, y..=y + m.u(BUTTON_H));
            let shown = button.intersect(view);
            let response = if shown.height() > 0.0 {
                ui.interact(shown, id.with("close_button"), Sense::click())
            } else {
                ui.interact(Rect::NOTHING, id.with("close_button"), Sense::hover())
            };
            let accent = c.accent.to_color32();
            let accent = if response.is_pointer_button_down_on() || response.hovered() {
                pressed(accent)
            } else {
                accent
            };
            clipped.rect_filled(button, m.u(BUTTON_RADIUS), accent);
            clipped.text(
                button.center(),
                Align2::CENTER_CENTER,
                "Close",
                font.clone(),
                c.text_on_accent.to_color32(),
            );
            close |= response.clicked();
        });
    close.then_some(Nav::Close)
}
