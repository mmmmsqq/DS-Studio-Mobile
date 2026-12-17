//! A plugin module's card content (`crate::plugins`): a status line (the format and vendor, the plugin's latency,
//! or why it is not running) and its params as sliders, a page at a time (the header's pop-out button opens the
//! plugin's own window). The sliders are the generic editor where the plugin has no window of its own (or it failed),
//! and each is a bound control: the recent control for REC and the CTRL menu, its moves `SetParam`s.
//!
//! Gridline plugins (`ds_gridline.clap`) have their original editor: the plugin file renders its own Gridline page
//! offscreen (`crate::plugins::gridline_ui`) and the card shows that image, with the pointer and the wheel passed
//! back to it and knob moves read back into the module's parameters.

use std::time::Duration;

use eframe::egui::{
    Align2, Color32, ColorImage, Id, MultiTouchInfo, Pos2, Rect, Sense, TextureHandle, TextureOptions, Ui, Vec2, pos2,
    vec2,
};

use crate::metrics::FontSize;
use crate::plugins::{self, State, gridline_ui};
use crate::song::ModuleInstance;
use crate::ui::UiCtx;
use crate::ui::widgets::{self, Control};

/// The status row and the page buttons, in U.
const ROW: f32 = 1.2;
/// One param slider, in U.
const SLIDER: f32 = 1.5;
/// The page buttons' width, in U.
const PAGE_W: f32 = 1.5;

/// A finger's button down waits this long after the touch-down before it goes to the editor: a second finger within
/// it makes the touch a pinch (the full screen page zooms) instead of a press on a knob. A tap shorter than it still
/// goes as its down and up together.
const PRESS_WAIT_S: f64 = 0.08;
/// The full screen page's zoom limits: 1 fits the whole editor; the fingers' spread zooms up to [`MAX_ZOOM`].
const MAX_ZOOM: f32 = 4.0;
/// The largest width (texels) the full screen page renders the editor at; it grows with the zoom.
const TEX_MAX: f32 = 2560.0;

/// The full screen page's pinch zoom: the editor image is `zoom` times the fitted page rect about its centre, moved
/// by `pan` ([`Self::image`]). 1 and no pan for the rack card (it never zooms) and until two fingers spread it.
#[derive(Clone, Copy, Debug)]
struct Zoom {
    zoom: f32,
    pan: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Zoom {
            zoom: 1.0,
            pan: Vec2::ZERO,
        }
    }
}

impl Zoom {
    /// The editor image's rect on the page: the fitted `rect` scaled by `zoom` about its centre, moved by `pan`. With
    /// zoom 1 it is `rect` itself.
    fn image(self, rect: Rect) -> Rect {
        Rect::from_center_size(rect.center() + self.pan, rect.size() * self.zoom)
    }

    /// One frame of a two-finger pinch on the full screen page: the content point under the fingers' centre stays
    /// under it while their spread zooms (1 fits the editor, up to [`MAX_ZOOM`]); their centre moving with it (a
    /// two-finger drag) pans. The zoomed image always covers `rect` (no gaps around it), and at zoom 1 it is the
    /// fitted `rect` again. `mt` is egui's multi-touch state for this frame.
    fn pinch(&mut self, rect: Rect, mt: MultiTouchInfo) {
        let delta = if mt.zoom_delta.is_finite() && mt.zoom_delta > 0.0 {
            mt.zoom_delta
        } else {
            1.0
        };
        let moved = if mt.translation_delta.x.is_finite() && mt.translation_delta.y.is_finite() {
            mt.translation_delta
        } else {
            Vec2::ZERO
        };
        let before = mt.center_pos - moved;
        let old = self.image(rect);
        // The content point under the fingers' centre before this frame, relative to the image's centre in
        // image-size units (independent of the zoom).
        let under = vec2(
            (before.x - old.center().x) / old.width().max(1.0),
            (before.y - old.center().y) / old.height().max(1.0),
        );
        self.zoom = (self.zoom * delta).clamp(1.0, MAX_ZOOM);
        let size = rect.size() * self.zoom;
        // Put that point under the fingers' centre now.
        let centre = pos2(
            mt.center_pos.x - under.x * size.x,
            mt.center_pos.y - under.y * size.y,
        );
        let limit = (size - rect.size()) / 2.0;
        self.pan = vec2(
            (centre.x - rect.center().x).clamp(-limit.x.max(0.0), limit.x.max(0.0)),
            (centre.y - rect.center().y).clamp(-limit.y.max(0.0), limit.y.max(0.0)),
        );
    }
}

/// A Gridline plugin's own editor, drawn offscreen into a texture. Holds the editor's handle and the
/// texture; `show` renders and feeds the pointer (the rack card and the full screen view share it).
pub(crate) struct GridlineCard {
    editor: Option<gridline_ui::Editor>,
    /// `Editor::create` was tried (a failed start falls back to the parameter sliders for good).
    tried: bool,
    texture: Option<TextureHandle>,
    /// The normalized params last sent to the editor.
    sent: Vec<f32>,
    /// The finger (touch id or [`crate::ui::MOUSE`]) holding the editor, and where it was last.
    finger: Option<u64>,
    /// The editor's left mouse button is down (sent, not yet lifted).
    left_down: bool,
    /// A press's position and time, until its button down goes: the pointer move to it goes first (so the editor's
    /// ImGui sees no jump from the stale pointer position, which would turn a knob on a tap), the button down after
    /// [`PRESS_WAIT_S`] with no second finger (a pinch never presses a knob).
    pending_down: Option<(f32, f32, f64)>,
    /// A finger went down here at this time; a still hold opens the editor's knob menu (a right click).
    press: Option<(Pos2, f64)>,
    /// A right button down was sent; its up follows next frame.
    right_up: Option<Pos2>,
    last: Pos2,
    /// The editor's content size (its own pixels), once measured.
    content: (u32, u32),
    /// The editor's view: the full screen page's pinch zoom (the card keeps it fitted).
    view: Zoom,
    /// The module last shown: another module's page starts fitted again.
    shown: Option<(i32, i32)>,
    /// The gridline text dialog was opened for the editor's current text box (Android).
    ime_dialog: bool,
}

impl Default for GridlineCard {
    fn default() -> Self {
        Self {
            editor: None,
            tried: false,
            texture: None,
            sent: Vec::new(),
            finger: None,
            left_down: false,
            pending_down: None,
            press: None,
            right_up: None,
            last: Pos2::ZERO,
            content: (0, 0),
            view: Zoom::default(),
            shown: None,
            ime_dialog: false,
        }
    }
}

impl std::fmt::Debug for GridlineCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GridlineCard")
            .field("have_editor", &self.editor.is_some())
            .field("content", &self.content)
            .finish_non_exhaustive()
    }
}

impl GridlineCard {
    /// The editor's content size, when its first frame has measured it.
    pub(crate) fn size(&self) -> Option<(u32, u32)> {
        (self.content.0 > 0 && self.content.1 > 0).then_some(self.content)
    }

    /// Draws the original Gridline editor for `module` in `rect`, forwarding the pointer and the wheel to it and
    /// reading its edits back into `module`'s parameters. `key` is the module's (channel id, instance id) for the
    /// widget id. Returns the module param indices the editor changed (≥ 1); `None` when the editor cannot start.
    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        key: (i32, i32),
        module: &mut ModuleInstance,
        zoomable: bool,
    ) -> Option<Vec<i32>> {
        let (path, id) = {
            let plugin = module.file.plugin.as_deref()?;
            if !gridline_ui::is_gridline(plugin) {
                return None;
            }
            (plugin.path.clone(), plugin.id.clone())
        };
        if !self.tried {
            self.tried = true;
            self.editor = gridline_ui::Editor::create(&path, &id);
        }
        let editor = self.editor.as_mut()?;
        if editor.failed() {
            return None;
        }

        // The editor's text boxes (ImGui input fields) edit through the app's own text dialog: the
        // offscreen editor's ImGui has no keyboard on a phone.
        #[cfg(target_os = "android")]
        {
            let field = Id::new(("gridline text", key.0, key.1));
            if let Some(result) = crate::android_text::poll(field) {
                if let Some(text) = result {
                    editor.set_text(&text);
                }
            }
            if editor.wants_text() {
                if !self.ime_dialog {
                    self.ime_dialog = true;
                    let seed = editor.text();
                    crate::android_text::open(field, ui.ctx(), &seed);
                }
            } else {
                self.ime_dialog = false;
            }
        }
        let ppp = ui.ctx().pixels_per_point();
        let n = module.params.len().saturating_sub(1);
        // Our normalized params (module params 1..) are the plugin's host parameters.
        let incoming: Vec<f32> = module.params.get(1..).map(|s| s.to_vec()).unwrap_or_default();
        if self.sent != incoming {
            editor.set_params(&incoming);
            self.sent = incoming;
        }

        let resp = ui.interact(
            rect,
            ui.id().with(("gridline editor", key.0, key.1)),
            Sense::click_and_drag(),
        );

        // The view: the fitted editor, or the full screen page's pinch zoom over it. The full screen page starts
        // fitted for each module; the card never zooms.
        if self.shown != Some(key) {
            self.shown = Some(key);
            self.view = Zoom::default();
        }
        if !zoomable {
            self.view = Zoom::default();
        }
        let now = ui.input(|i| i.time);
        let multi = ui.input(|i| i.multi_touch());
        if zoomable && let Some(mt) = multi {
            self.view.pinch(rect, mt);
        }
        let image = self.view.image(rect);

        // Pointer, finger steps and wheel back to the editor (logical coordinates: the editor's content size from
        // its last frame, the zoomed image's rect on this page), before the frame so its move lands in it.
        let cw = editor.content.0.max(1) as f32;
        let ch = editor.content.1.max(1) as f32;
        let to_ui = |p: Pos2| {
            (
                (p.x - image.left()) / image.width().max(1.0) * cw,
                (p.y - image.top()) / image.height().max(1.0) * ch,
            )
        };
        let click = ui.ctx().options(|o| o.input_options.max_click_dist);
        if let Some(p) = self.right_up.take() {
            let (x, y) = to_ui(p);
            editor.pointer(6, x, y);
        }
        // Two fingers: a pinch (the full screen page zooms) — never a press on a knob. A press still waiting for its
        // button down is dropped; one already down is lifted where the pointer last was, and the rest of the touch
        // (until every finger lifts) goes to nobody: a finger moving after a pinch moves no knob.
        if multi.is_some() {
            if self.left_down {
                let (x, y) = to_ui(self.last);
                editor.pointer(2, x, y);
            }
            (self.finger, self.left_down, self.pending_down, self.press) = (None, false, None, None);
        } else if let Some((_, _, t0)) = self.pending_down {
            if self.finger.is_none() {
                self.pending_down = None;
            } else if now - t0 >= PRESS_WAIT_S {
                // A press held past the wait is no pinch's: its button down goes, at where the finger is now.
                self.pending_down = None;
                let (x, y) = to_ui(self.last);
                editor.pointer(1, x, y);
                self.left_down = true;
            }
        }
        if ui.input(crate::ui::focus_lost) {
            if self.left_down {
                editor.pointer(2, 0.0, 0.0);
            }
            (self.finger, self.left_down, self.pending_down, self.press, self.right_up) =
                (None, false, None, None, None);
        }
        for f in crate::ui::fingers(ui, resp.id) {
            use crate::ui::Finger;
            match f {
                Finger::Down(fid, at) if multi.is_none() && self.finger.is_none() && rect.contains(at) => {
                    let (x, y) = to_ui(at);
                    // The move to the press first: the editor's ImGui must not read the jump from the stale pointer
                    // position as a knob drag (which turns a knob on a tap). The button down follows once the wait
                    // passes with no second finger (a pinch presses no knob).
                    editor.pointer(0, x, y);
                    self.pending_down = Some((x, y, now));
                    self.finger = Some(fid);
                    self.left_down = false;
                    self.press = Some((at, now));
                    self.last = at;
                }
                Finger::Move(fid, at) if self.finger == Some(fid) => {
                    let (x, y) = to_ui(at);
                    editor.pointer(0, x, y);
                    if self.press.is_some_and(|(origin, _)| at.distance(origin) > click) {
                        self.press = None;
                    }
                    self.last = at;
                }
                Finger::Up(fid, at) if self.finger == Some(fid) => {
                    let (x, y) = to_ui(at);
                    if let Some((dx, dy, _)) = self.pending_down.take() {
                        // A tap shorter than a frame: the down, the move to where it lifted and the up together.
                        editor.pointer(1, dx, dy);
                        editor.pointer(0, x, y);
                        editor.pointer(2, x, y);
                    } else if self.left_down {
                        editor.pointer(2, x, y);
                    }
                    (self.finger, self.left_down, self.press) = (None, false, None);
                }
                _ => {}
            }
        }
        // A still finger held on the editor opens the editor's knob menu (Gridline opens it on a right click): lift the
        // left button, then a right button down (its up next frame).
        if self.left_down
            && self.press.is_some_and(|(_, t0)| now - t0 >= 0.5)
            && self.finger.is_some()
        {
            let (x, y) = to_ui(self.last);
            editor.pointer(2, x, y);
            editor.pointer(5, x, y);
            self.left_down = false;
            self.press = None;
            self.right_up = Some(self.last);
        }
        // Mouse hover (no finger down, no pinch): the editor sees the pointer move.
        if self.finger.is_none() && multi.is_none() {
            let hover = ui.input(|i| i.pointer.hover_pos());
            if let Some(p) = hover.filter(|p| rect.contains(*p)) {
                let (x, y) = to_ui(p);
                editor.pointer(0, x, y);
            }
        }
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                editor.wheel(scroll / 50.0);
            }
        }

        // Render at the rect's pixel width, keeping the editor's content aspect once measured. The full screen page
        // renders wider as it zooms, so zoomed details (small text, thin knobs) stay sharp.
        let base = ((rect.width() * ppp).round() as u32).clamp(64, 1600);
        let w = if zoomable {
            ((base as f32 * self.view.zoom).round() as u32).clamp(64, TEX_MAX as u32)
        } else {
            base
        };
        let h = {
            let c = editor.content;
            if c.0 > 0 && c.1 > 0 {
                ((w as f32) * c.1 as f32 / c.0 as f32).round() as u32
            } else {
                ((rect.height() * ppp).round() as u32).max(64)
            }
        };
        let (rgba, content_size) = {
            let pixels = editor.render(w, h)?;
            (
                ColorImage::from_rgba_unmultiplied([w as usize, h as usize], pixels),
                editor.content,
            )
        };
        self.content = content_size;
        let tex_id = match &mut self.texture {
            Some(t) => {
                t.set(rgba, TextureOptions::LINEAR);
                t.id()
            }
            None => {
                let t = ui
                    .ctx()
                    .load_texture("gridline editor", rgba, TextureOptions::LINEAR);
                let id = t.id();
                self.texture = Some(t);
                id
            }
        };

        // Show the image: exactly in `rect`, or scaled about its centre for the full screen page's pinch zoom and
        // clipped to the page.
        {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter()
                .with_clip_rect(rect)
                .image(tex_id, image, uv, Color32::WHITE);
        }

        // A knob menu's `Create automation clip`: ask the app for an automation track on that module param.
        for k in editor.take_automate() {
            if k >= 0 && (k as usize) < n {
                gridline_ui::request_automate(key.0, key.1, k + 1);
            }
        }

        // Read back editor edits (normalized) into the module's parameters.
        let mut changed = Vec::new();
        if n > 0 {
            let mut out = vec![0f32; n];
            let got = editor.params(&mut out).min(n);
            for k in 0..got {
                let v = out[k].clamp(0.0, 1.0);
                if let Some(slot) = module.params.get_mut(k + 1)
                    && (*slot - v).abs() > 1e-4
                {
                    *slot = v;
                    changed.push((k + 1) as i32);
                }
            }
        }
        // Keep the frame fresh while the editor shows (animated dials, meters, hover effects).
        ui.ctx().request_repaint_after(Duration::from_millis(40));
        Some(changed)
    }
}

/// A plugin card's own state: its page of params, or the Gridline editor.
#[derive(Debug, Default)]
pub(super) struct PluginCard {
    page: usize,
    gridline: GridlineCard,
}

impl PluginCard {
    /// The Gridline editor's content size, when its first frame has measured it.
    pub(super) fn gridline_size(&self) -> Option<(u32, u32)> {
        self.gridline.size()
    }
}

/// Draws module `module`'s plugin card in `content` (the module is on the channel with id `channel_id`); `ink` is the
/// channel colour. Returns the params the user moved (module indices, ≥ 1) and the last one pressed.
pub(super) fn show(
    ui: &mut Ui,
    cx: &UiCtx,
    content: Rect,
    channel_id: i32,
    module: &mut ModuleInstance,
    card: &mut PluginCard,
    ink: Color32,
) -> (Vec<i32>, Option<i32>) {
    // Gridline plugins: their own editor page, drawn by the plugin offscreen.
    if module.file.plugin.as_deref().is_some_and(gridline_ui::is_gridline)
        && let Some(changed) = card
            .gridline
            .show(ui, content, (channel_id, module.instance_id), module, false)
    {
        let last = changed.last().copied();
        return (changed, last);
    }

    let (m, colors) = (cx.m, &cx.theme.colors);
    let u = m.u(1.0);
    let text = colors.text.to_color32();
    let id = ui
        .id()
        .with(("plugin card", channel_id, module.instance_id));
    let row = Rect::from_min_size(content.min, vec2(content.width(), ROW * u));
    let state = plugins::state(channel_id, module.instance_id);
    let live = match &state {
        Some(State::Live(info)) => Some(info.clone()),
        _ => None,
    };
    // The status line, left; the page buttons, right. The plugin's own editor window opens with the card header's
    // pop-out button.
    let mut right = row.right();
    let count = module.params.len().saturating_sub(1);
    let per_page = (((content.height() - ROW * u) / (SLIDER * u)).floor() as usize).max(1);
    let pages = count.div_ceil(per_page).max(1);
    card.page = card.page.min(pages - 1);
    if pages > 1 {
        for (k, (label, step)) in [("<", -1isize), (">", 1)].into_iter().enumerate() {
            let left = right - (2 - k) as f32 * PAGE_W * u;
            let rect = Rect::from_min_size(pos2(left, row.top()), vec2(PAGE_W * u, ROW * u));
            let c = Control {
                label_font: FontSize::Pt10,
                ..Control::new(id.with(("page", k)), rect, label, ink, 0.0)
            };
            if widgets::text_button(ui, cx, &c).clicked() {
                card.page = (card.page as isize + step).rem_euclid(pages as isize) as usize;
            }
        }
        right -= 2.0 * PAGE_W * u;
    }
    let plugin = module.file.plugin.as_deref();
    let status = match (&state, plugin) {
        (_, None) => "No plugin".to_owned(),
        (Some(State::Missing(why)), _) => why.clone(),
        (_, Some(p)) => match &live {
            Some(info) if info.stopped.is_some() => info.stopped.clone().unwrap_or_default(),
            Some(info) if info.editor_failed.is_some() => {
                info.editor_failed.clone().unwrap_or_default()
            }
            Some(info) => {
                let mut s = p.format_label().to_owned();
                if !p.vendor.is_empty() {
                    s = format!("{s} · {}", p.vendor);
                }
                if info.latency > 0 {
                    s = format!("{s} · latency {} samples", info.latency);
                }
                if pages > 1 {
                    s = format!("{s} · {}/{pages}", card.page + 1);
                }
                s
            }
            None => format!("{} · not running", p.format_label()),
        },
    };
    let status_rect = row.with_max_x(right).shrink2(vec2(0.2 * u, 0.0));
    let font = m.font_id(FontSize::Pt10);
    widgets::truncated(
        ui.painter(),
        status_rect,
        Align2::LEFT_CENTER,
        &status,
        font,
        text,
        5,
    );

    // The params of the page.
    let (mut changed, mut pressed) = (Vec::new(), None);
    let names: Vec<(String, f32)> = (plugin.iter())
        .flat_map(|p| p.params.iter().map(|p| (p.name.clone(), p.default)))
        .collect();
    let first = card.page * per_page;
    for (k, index) in (first..count.min(first + per_page)).enumerate() {
        let param = index + 1;
        let top = row.bottom() + k as f32 * SLIDER * u;
        let rect =
            Rect::from_min_size(pos2(content.left(), top), vec2(content.width(), SLIDER * u))
                .shrink2(vec2(0.3 * u, 0.0));
        let (name, default) = names.get(index).cloned().unwrap_or_default();
        let c = Control {
            value_text: true,
            disabled: live.is_none(),
            ..Control::new(id.with(("param", param)), rect, &name, ink, default)
        };
        let (channel, instance) = (channel_id, module.instance_id);
        let display = |v: f32| {
            plugins::param_text(channel, instance, param, v)
                .unwrap_or_else(|| format!("{:.0}%", v * 100.0))
        };
        let Some(value) = module.params.get_mut(param) else {
            continue;
        };
        // A plugin's parameter name is the plugin's: drawn as written (not translated).
        let response =
            crate::i18n::untranslated(|| widgets::h_slider(ui, cx, &c, value, display));
        if response.changed() {
            changed.push(param as i32);
        }
        if response.is_pointer_button_down_on() || response.changed() {
            pressed = Some(param as i32);
        }
    }
    (changed, pressed)
}


#[cfg(test)]
mod tests {
    use super::*;

    /// egui's multi-touch state for two fingers: their centre, their spread's change and the centre's move.
    fn touch(center: Pos2, zoom_delta: f32, moved: Vec2) -> MultiTouchInfo {
        MultiTouchInfo {
            start_time: 0.0,
            start_pos: center,
            center_pos: center,
            num_touches: 2,
            zoom_delta,
            zoom_delta_2d: Vec2::splat(zoom_delta),
            rotation_delta: 0.0,
            translation_delta: moved,
            force: 0.0,
        }
    }

    const PAGE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 100.0));

    /// Where `p` lies in the editor's content, as a fraction of the image's width and height (which the zoom does
    /// not change): the same content point on the page is at the same fraction before and after a pinch.
    fn content(view: Zoom, p: Pos2) -> Vec2 {
        let image = view.image(PAGE);
        vec2(
            (p.x - image.left()) / image.width(),
            (p.y - image.top()) / image.height(),
        )
    }

    #[test]
    fn a_pinch_zooms_about_the_fingers_keeping_their_content_point_under_them() {
        let mut view = Zoom::default();
        let at = pos2(75.0, 25.0);
        view.pinch(PAGE, touch(at, 2.0, Vec2::ZERO));
        assert_eq!(view.zoom, 2.0);
        // The content that was under the fingers (3/4 across, 1/4 down the editor) is still there.
        assert_eq!(content(view, at), vec2(0.75, 0.25));
        // So the image's centre moved off the page's centre by the pinch's off-centre point.
        assert_eq!(view.pan, vec2(-25.0, 25.0));
    }

    #[test]
    fn a_two_finger_drag_pans_by_the_move_and_keeps_the_zoom() {
        let mut view = Zoom::default();
        view.pinch(PAGE, touch(pos2(50.0, 50.0), 2.0, Vec2::ZERO));
        assert_eq!((view.zoom, view.pan), (2.0, Vec2::ZERO));
        view.pinch(PAGE, touch(pos2(60.0, 45.0), 1.0, vec2(10.0, -5.0)));
        assert_eq!((view.zoom, view.pan), (2.0, vec2(10.0, -5.0)));
    }

    #[test]
    fn pinching_together_returns_to_the_fitted_editor() {
        let mut view = Zoom::default();
        view.pinch(PAGE, touch(pos2(75.0, 25.0), 2.0, Vec2::ZERO));
        view.pinch(PAGE, touch(pos2(75.0, 25.0), 0.3, Vec2::ZERO));
        assert_eq!((view.zoom, view.pan), (1.0, Vec2::ZERO));
        assert_eq!(view.image(PAGE), PAGE);
    }

    #[test]
    fn the_zoom_stops_at_its_limits() {
        let mut view = Zoom::default();
        for _ in 0..10 {
            view.pinch(PAGE, touch(pos2(50.0, 50.0), 2.0, Vec2::ZERO));
        }
        assert_eq!(view.zoom, MAX_ZOOM);
        for _ in 0..10 {
            view.pinch(PAGE, touch(pos2(50.0, 50.0), 0.5, Vec2::ZERO));
        }
        assert_eq!((view.zoom, view.pan), (1.0, Vec2::ZERO));
    }

    #[test]
    fn the_zoomed_image_always_covers_the_page() {
        let mut view = Zoom::default();
        // A pinch centred well off the page pulls the image towards it; it stops at the page's edge.
        view.pinch(PAGE, touch(pos2(200.0, 100.0), 2.0, Vec2::ZERO));
        let image = view.image(PAGE);
        assert!(image.left() <= PAGE.left() && image.top() <= PAGE.top());
        assert!(image.right() >= PAGE.right() && image.bottom() >= PAGE.bottom());
        // And further pinches at an edge keep it covering the page.
        for at in [pos2(0.0, 0.0), pos2(100.0, 100.0), pos2(0.0, 100.0)] {
            view.pinch(PAGE, touch(at, 1.5, Vec2::ZERO));
            let image = view.image(PAGE);
            assert!(image.left() <= PAGE.left() && image.top() <= PAGE.top());
            assert!(image.right() >= PAGE.right() && image.bottom() >= PAGE.bottom());
        }
    }

    #[test]
    fn a_fingers_state_that_is_not_a_number_is_no_zoom_or_move() {
        let mut view = Zoom::default();
        view.pinch(PAGE, touch(pos2(50.0, 50.0), f32::NAN, Vec2::new(f32::NAN, 0.0)));
        assert_eq!((view.zoom, view.pan), (1.0, Vec2::ZERO));
    }
}
