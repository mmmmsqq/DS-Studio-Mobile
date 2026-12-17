//! A Gridline plugin's own editor full screen, from its rack card's full screen button: the plugin page rendered as
//! large as the screen holds it, its aspect kept and centred, over the dimmed screen. It drives the same editor as the
//! card (`plugin_card::GridlineCard`): the pointer and the wheel go to it, and its knob moves come back into the
//! module's parameters. Two fingers pinch the page: it zooms about them, from the fitted editor (1) up to 4×, a
//! two-finger drag pans, and a pinch never presses a knob (the card's press waits for the second finger to stay no
//! pinch). The close X or `close` (Escape, Back) closes it.

use eframe::egui::{self, Area, Id, LayerId, Order, Rect, Sense, Vec2, pos2, vec2};

use super::{AppCtx, Nav};
use crate::icons::{IconId, draw_icon};
use crate::ui::anim;
use crate::ui::buttons::filled_circle_button;
use crate::ui::rack::plugin_card::GridlineCard;

/// The close X's disc (U): the corner logo's (`main_screen`), 2.1 U in from the screen's right and 0.2 U down, which it
/// covers.
const CLOSE: f32 = 1.5;
const CLOSE_AT: (f32, f32) = (2.1, 0.2);

/// The editor shown: its texture and the pointer's.
#[derive(Default)]
pub struct State {
    card: GridlineCard,
}

/// Shows the editor of Gridline plugin module `module` on `channel` full screen. `Nav::Close` once it closes, or once
/// the module or its plugin is gone.
pub fn show(
    state: &mut State,
    ui: &egui::Ui,
    app: &mut AppCtx,
    channel: usize,
    module: i32,
) -> Option<Nav> {
    let gridline = (app.song.channels.get(channel))
        .and_then(|ch| ch.rack.get(module))
        .and_then(|m| m.file.plugin.as_deref())
        .is_some_and(crate::plugins::gridline_ui::is_gridline);
    if !gridline {
        return Some(Nav::Close);
    }
    let ctx = ui.ctx().clone();
    if crate::ui::close_pressed(&ctx) {
        return close(state);
    }
    let (m, c) = (app.cx.m, &app.cx.theme.colors);
    let (id, screen, bg) = (
        Id::new("gridline full screen"),
        app.regions.screen,
        c.background.to_color32(),
    );
    crate::ui::backdrop(&ctx, id);
    let dim = ctx.layer_painter(LayerId::new(Order::Middle, id.with("backdrop")));
    dim.rect_filled(screen, 0.0, anim::dim(bg, anim::DIM_ALPHA));
    // The editor between the close X's column and its mirror on the left.
    let disc = Rect::from_min_size(
        pos2(
            screen.right() - m.u(CLOSE_AT.0),
            screen.top() + m.u(CLOSE_AT.1),
        ),
        Vec2::splat(m.u(CLOSE)),
    );
    let area = screen.shrink2(vec2(m.u(CLOSE_AT.0), 0.0));
    let rect = crate::ui::rack::lemon_card::fit(area, state.card.size().unwrap_or((440, 300)));
    let (mut changed, mut closed, mut running) = (Vec::new(), false, true);
    if let Some(ch) = app.song.channels.get_mut(channel) {
        let Some(module_ref) = ch.rack.get_mut(module) else {
            return Some(Nav::Close);
        };
        let ch_id = ch.id;
        Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .constrain(false)
            .fade_in(false)
            .show(&ctx, |ui| {
                ui.allocate_exact_size(screen.size(), Sense::hover());
                match state
                    .card
                    .show(ui, rect, (ch_id, module), module_ref, true)
                {
                    Some(c) => changed = c,
                    None => {
                        running = false;
                        closed = true;
                    }
                }
                // The busy screen's abort: a `background` disc, the X in `text`.
                let x = filled_circle_button(ui, id.with("close"), disc.center(), disc.width(), bg);
                draw_icon(
                    ui.painter(),
                    disc,
                    IconId::Close,
                    c.text.to_color32(),
                    0.7,
                    m,
                );
                if x.clicked() {
                    closed = true;
                }
            });
    } else {
        return Some(Nav::Close);
    }
    if !changed.is_empty() {
        app.channel_param_edited();
        for index in changed {
            let value = (app.song.channels.get(channel))
                .and_then(|ch| ch.rack.get(module))
                .and_then(|m| m.param(index))
                .unwrap_or_default();
            let change = crate::ui::rack::ParamChange {
                channel,
                instance_id: module,
                index,
                value,
            };
            app.audio.send(change.command());
        }
    }
    if closed || !running {
        return close(state);
    }
    None
}

/// Closes it, letting go of its editor's texture.
fn close(state: &mut State) -> Option<Nav> {
    *state = State::default();
    Some(Nav::Close)
}
