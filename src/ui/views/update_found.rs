//! The "new version found" dialog: the update check (at start or `Check now`) found a release newer than this build
//! and the user has not ignored it. A floating dialog like What's New's: `New version found`, the version and the
//! release date, the release's notes (wrapped, scrolling), then three buttons: `Repository` (opens the GitHub
//! repository), `Ignore` (this version is not announced again; a newer one still is) and `View` (opens the project's
//! website). Escape, a tap outside, or any button closes it.

use std::sync::Arc;

use eframe::egui::{self, Align2, Area, Color32, Galley, Id, LayerId, Order, Rect, Sense, pos2, vec2};

use super::{AppCtx, Nav};
use crate::metrics::FontSize;
use crate::ui::anim;
use crate::ui::widgets::pressed;

// Sizes in U.
const WIDTH: f32 = 16.0;
const SIDE_ROOM: f32 = 2.0;
const PAD: f32 = 0.8;
const RADIUS: f32 = 0.4;
const MARGIN_LANDSCAPE: f32 = 1.25;
const MARGIN_PORTRAIT: f32 = 0.5;
const GAP: f32 = 0.5;
const ITEM_GAP: f32 = 0.25;
const BUTTON_GAP: f32 = 0.85;
const BUTTON_H: f32 = 1.2;
const BUTTON_W: f32 = 5.0;
const BUTTON_SPACE: f32 = 0.25;
const BUTTON_RADIUS: f32 = 0.25;
/// The border, in device pixels, and its mix of `text` into `menuFill`.
const BORDER_PX: f32 = 2.0;
const BORDER_TEXT: f32 = 0.45;
const BODY_ALPHA: f32 = 0.85;
const DIVIDER_ALPHA: f32 = 0.18;

/// What the dialog keeps while it shows: the release laid out for this width and how far it is scrolled.
#[derive(Default)]
pub struct State {
    version: String,
    width: f32,
    paragraphs: Vec<Arc<Galley>>,
    scroll: f32,
}

/// `a` mixed into `b` by `t`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let ch = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

/// The release's date as the dialog shows it: `2026-12-12T19:48:32Z` → `2026-12-12 19:48:32`.
pub fn date(published: &str) -> String {
    published.trim().trim_end_matches('Z').replace('T', " ")
}

/// Shows the dialog over everything; returns `Nav::Close` once it closes. `None` while there is no newer release.
pub fn show(state: &mut State, ui: &mut egui::Ui, app: &mut AppCtx) -> Option<Nav> {
    let latest = crate::update::status().latest.clone()?;
    let ctx = ui.ctx().clone();
    let (cx, screen) = (&app.cx, app.regions.screen);
    let (m, c) = (cx.m, &cx.theme.colors);
    let id = Id::new("update_found");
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
    let version = latest.version().to_owned();
    if state.version != version || (state.width - inner_w).abs() > 0.5 {
        state.version = version.clone();
        state.width = inner_w;
        state.scroll = 0.0;
        let mut lines: Vec<String> = vec![
            format!("{}: {}", crate::i18n::tr("Version"), latest.version()),
            format!("{}: {}", crate::i18n::tr("Updated"), date(&latest.published_at)),
            String::new(),
        ];
        lines.extend(
            latest
                .body
                .lines()
                .map(|l| l.trim_start_matches('#').trim().to_owned()),
        );
        state.paragraphs = lines
            .into_iter()
            .filter(|l| !l.is_empty())
            .map(|line| {
                let color = if line.starts_with('-') || line.starts_with('*') {
                    text.gamma_multiply(BODY_ALPHA)
                } else {
                    text
                };
                ctx.fonts_mut(|f| f.layout(line, font.clone(), color, inner_w))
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
            let painter = ctx.layer_painter(ui.layer_id());
            let radius = m.u(RADIUS).min(rect.width().min(rect.height()) / 2.0);
            let fill = c.menu_fill.to_color32();
            let border = BORDER_PX / m.ppp();
            painter.rect_filled(rect.expand(border), radius + border, mix(fill, text, BORDER_TEXT));
            painter.rect_filled(rect, radius, fill);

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
                pos2(view.center().x, y),
                Align2::CENTER_TOP,
                "New version found",
                font.clone(),
                text,
            );
            y += line_h + m.u(GAP);
            let divider = Rect::from_x_y_ranges(left..=right, y..=y + 1.0 / m.ppp());
            clipped.rect_filled(divider, 0.0, text.gamma_multiply(DIVIDER_ALPHA));
            y += 1.0 / m.ppp() + m.u(GAP);
            for paragraph in &state.paragraphs {
                let ph = paragraph.size().y;
                if y + ph > view.top() && y < view.bottom() {
                    clipped.galley(pos2(left, y), paragraph.clone(), text);
                }
                y += ph + gap;
            }
            y += m.u(BUTTON_GAP);
            // The three buttons along the bottom: `Repository` on the left; `Ignore` and `View` on the right.
            let bw = m.u(BUTTON_W).min((right - left - 2.0 * m.u(BUTTON_SPACE)) / 3.0);
            let bh = m.u(BUTTON_H);
            let close_bottom = |shown: Rect, id: Id, label: &str, accent: bool| -> bool {
                let response = if shown.height() > 0.0 {
                    ui.interact(shown, id, Sense::click())
                } else {
                    ui.interact(Rect::NOTHING, id, Sense::hover())
                };
                let base = if accent {
                    c.accent.to_color32()
                } else {
                    c.menu_fill.to_color32()
                };
                let fill = if response.is_pointer_button_down_on() || response.hovered() {
                    pressed(base)
                } else {
                    base
                };
                clipped.rect_filled(shown, m.u(BUTTON_RADIUS), fill);
                let ink = if accent {
                    c.text_on_accent.to_color32()
                } else {
                    text
                };
                clipped.text(shown.center(), Align2::CENTER_CENTER, label, font.clone(), ink);
                response.clicked()
            };
            let repo = Rect::from_min_size(pos2(left, y), vec2(bw, bh));
            let ignore = Rect::from_min_size(pos2(right - 2.0 * bw - m.u(BUTTON_SPACE), y), vec2(bw, bh));
            let viewb = Rect::from_min_size(pos2(right - bw, y), vec2(bw, bh));
            if close_bottom(repo.intersect(view), id.with("repo"), "Repository", false) {
                ctx.open_url(egui::OpenUrl::new_tab(crate::update::REPO_URL));
                close = true;
            }
            if close_bottom(ignore.intersect(view), id.with("ignore"), "Ignore", false) {
                crate::update::ignore(&version);
                close = true;
            }
            if close_bottom(viewb.intersect(view), id.with("view"), "View", true) {
                ctx.open_url(egui::OpenUrl::new_tab(crate::update::WEBSITE_URL));
                close = true;
            }
        });
    close.then_some(Nav::Close)
}
