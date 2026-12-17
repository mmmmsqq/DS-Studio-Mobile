// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! A small effect's editor: painting and hit regions (platform independent). The Lemon "Pith" plugin look, as Lemon
//! Delay's, laid out as the original's editor: outlined cards under ruled headings holding knobs where the original
//! has knobs, faders where it has sliders and radio lists where it has radio buttons, a well that pictures the
//! settings, the hint well and the wordmark.
//!
// spec: plugins/lemon-small-effects.md (§2 the frame, §3 hints), the plugin pages (plugins/lemon-soft-clipper.md,
// lemon-fast-distortion.md, lemon-balance.md, lemon-stereo-enhancer.md, lemon-transient-processor.md, lemon-chorus.md,
// lemon-stereo-shaper.md; each §2 controls); ui/lemon-design.md §11.1

use os_theme::design::lemon as brand;
use os_theme::Palette;
use os_ui::kit::eq as keq;
use os_ui::kit::lemon::{self, plug};
use os_ui::kit::{inst, State};
use os_ui::{Canvas, Color, Font, Rect};

use crate::{Control, Mark, Spec, MAX};

/// Dials bigger than this get the thicker arc.
const SMALL: f32 = 19.0;

const RULE: Color = Color::rgb(0x3c3c3c);
const HEADING: Font = Font::condensed(11, 0).bold();
const LABEL: Font = Font::new(10).bold();
const HINT: Font = Font::new(11);
const VALUE: Font = Font::new(11).bold();
const MARK_BIG: Font = Font::condensed(22, 0).bold();
const MARK_SMALL: Font = Font::condensed(10, 0).bold();
/// 分段按钮的名字（小一号，六个 / 七个字也放得下）。
const SEGMENT: Font = Font::new(8).bold();
/// 分段按钮选中格上的深色字（强调色填底时用）。
const SEGMENT_INK: Color = Color::rgb(0x171a1e);

/// Read access to parameter values by id.
pub trait Model {
    fn norm(&self, id: &str) -> f32;
    fn plain(&self, id: &str) -> f32;
    fn text(&self, id: &str) -> String;
}

impl Model for os_plugkit::vals::Vals {
    fn norm(&self, id: &str) -> f32 {
        os_plugkit::vals::Vals::norm(self, id)
    }
    fn plain(&self, id: &str) -> f32 {
        os_plugkit::vals::Vals::plain(self, id)
    }
    fn text(&self, id: &str) -> String {
        os_plugkit::vals::Vals::text(self, id)
    }
}

/// What a region of the editor does when clicked or dragged.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// Vertical drag / wheel; menu on right click.
    Knob(String),
    /// As a knob, the drag over the fader's travel (px).
    Fader(String, f32),
    /// One position of a selector (click picks it).
    Choice(String, i32),
    /// A text field (a click types in its text).
    Text(String),
    /// A preset button ([`Spec::presets`]): a click applies preset `n`.
    Preset(usize),
    /// The wordmark (the About menu).
    Logo,
}

impl Target {
    /// The setting's id ("" for the wordmark and the presets).
    pub fn id(&self) -> &str {
        match self {
            Target::Knob(id) | Target::Fader(id, _) | Target::Choice(id, _) | Target::Text(id) => id,
            Target::Preset(_) | Target::Logo => "",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Hit {
    pub r: Rect,
    pub t: Target,
}

/// The pointer and the pressed control.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewState {
    pub mouse: Option<(f32, f32)>,
    pub pressed: Option<Target>,
    /// The saved state the text fields show ([`Control::Text`]).
    pub raw: Vec<u8>,
    /// The settings as the sound plays them, stored values outside the ranges included: the display pictures these
    /// (spec §2 Display). Empty: the parameters' values.
    pub settings: Vec<i32>,
}

struct Ui<'a> {
    c: &'a mut Canvas,
    t: &'a Palette,
    m: &'a dyn Model,
    st: &'a ViewState,
    hits: Vec<Hit>,
    /// 强调色（旋钮弧线、强调用的文字）：`Spec::accent`，没写就是主题的柠檬黄。
    accent: Color,
    /// 卡片 heading 的颜色：`Spec::accent`，没写就是主题的灰。
    heading: Color,
}

impl Ui<'_> {
    fn hit(&mut self, r: Rect, t: Target) {
        self.hits.push(Hit { r, t });
    }
    fn state(&self, r: Rect, t: &Target) -> State {
        let pressed = self.st.pressed.as_ref() == Some(t);
        let hover = !pressed && self.st.pressed.is_none() && self.st.mouse.is_some_and(|(x, y)| r.contains(x, y));
        State { hover, pressed, ..State::NORMAL }
    }
}

/// The settings shown (the first `n` of `MAX`).
pub fn values(spec: &Spec, m: &dyn Model) -> [i32; MAX] {
    std::array::from_fn(|k| spec.settings.get(k).map_or(0, |s| m.plain(s.id).round() as i32))
}

/// A preset button's height and the gap between its rows.
const PRESET_H: f32 = 17.0;
const PRESET_ROW: f32 = PRESET_H + 3.0;

/// Paints the editor; `hint` (empty when the host shows it) goes in the hint well, or over the display's top-left
/// corner. `meters` are the sound's live levels ([`crate::Levels`], read from [`crate::Meters`]), which `Spec::paint`
/// draws — the single meter's three values and the three bands' each.
///
/// 画法分四层：`Spec::backdrop`（整个面板的底色，可做浅色渐变）→ 卡片与控件（旋钮弧线、旋钮数值、选中项用
/// `Spec::accent`）→ 显示、预设、`Spec::paint` → 字标（`Spec::brand` 为 false 时整块跳过）与提示井。`backdrop`
/// 与 `accent` 没写的插件走的还是原来那条路，画出来与加这三项之前完全一样。
pub fn paint(spec: &Spec, c: &mut Canvas, t: &Palette, m: &dyn Model, st: &ViewState, hint: &str, meters: crate::Levels) -> Vec<Hit> {
    // 强调色：插件没指定就用主题的柠檬黄（旧插件走的还是原来那条路，一个像素都不变）。
    let accent = spec.accent.unwrap_or(brand::MAIN);
    let heading_ink = spec.accent.unwrap_or(plug::DIM);
    let panel = Rect::new(0.0, 0.0, spec.size.0 as f32, spec.size.1 as f32);
    let mut ui = Ui { c, t, m, st, hits: Vec::new(), accent, heading: heading_ink };
    ui.c.begin_frame(None);
    ui.c.clear(plug::BG);
    // 第一步：自定义底色最先画（整个面板），卡片、控件、文字都压在它上面；没写就是主题的深色。
    if let Some(backdrop) = spec.backdrop {
        backdrop(ui.c, panel);
    }
    for card in spec.cards {
        lemon::plug_panel(ui.c, Rect::span(card.x0, card.x1, card.y0, card.y1));
        if !card.heading.is_empty() {
            heading(&mut ui, card.x0, card.x1, card.y0 - 12.0, card.heading);
        }
    }
    for control in spec.controls {
        match *control {
            Control::Knob { id, cx, cy, r, caption, bipolar } => knob(&mut ui, id, cx, cy, r, caption, bipolar),
            Control::Choice { id, x, top, names } => {
                let min = spec.index(id).map_or(0, |k| spec.settings[k].range.0);
                choices(&mut ui, id, x, top, min, names);
            }
            Control::Segments { id, x0, x1, y, names } => {
                let min = spec.index(id).map_or(0, |k| spec.settings[k].range.0);
                segments(&mut ui, id, Rect::span(x0, x1, y, y + 18.0), min, names);
            }
            Control::Fader { id, x, top, bot, label, col, bipolar, marks } => fader(&mut ui, id, x, top, bot, label, col, bipolar, marks),
            Control::Shape { id, cx, cy } => {
                let range = spec.index(id).map_or((0, 1), |k| spec.settings[k].range);
                shape(&mut ui, id, cx, cy, range);
            }
            Control::Tile { id, x0, y0, x1, y1, caption } => tile(&mut ui, id, Rect::span(x0, x1, y0, y1), caption),
            Control::Text { id, x0, y0, x1, y1, show, .. } => {
                let (text, status) = show(&st.raw);
                text_field(&mut ui, id, Rect::span(x0, x1, y0, y1), &text, &status);
            }
        }
    }
    if let Some(d) = &spec.display {
        lemon::plug_well(ui.c, d.r, 6.0);
        let n = spec.settings.len();
        let v = if st.settings.len() == n { st.settings.clone() } else { values(spec, m)[..n].to_vec() };
        (d.draw)(ui.c, d.r, &v);
    }
    for &(cx, top, s) in spec.labels {
        inst::caption(ui.c, ui.t, cx, top, s, false);
    }
    preset_buttons(&mut ui, spec);
    // 插件的自定义绘制：卡片、控件、显示都画完之后一次，参数值就是旋钮显示的那一份。
    if let Some(paint) = spec.paint {
        let n = spec.settings.len();
        let v = values(spec, m)[..n].to_vec();
        let area = spec.display.as_ref().map_or(Rect::new(0.0, 0.0, spec.size.0 as f32, spec.size.1 as f32), |d| d.r);
        paint(ui.c, area, &v, meters);
    }
    // 最后一步：字标（LEMON 水印）：`brand == false` 时整块跳过，连它的点击区（About 菜单）一起，免得多一块看不见的
    // 按钮；`mark` 留个空矩形，下面提示井的让位判断就自然不生效。
    let mark = if spec.brand { logo(&mut ui, spec) } else { Rect::new(0.0, 0.0, 0.0, 0.0) };
    let lh = ui.c.line_height(HINT);
    match (spec.hint, &spec.display) {
        (Some(mut well), _) => {
            if well.y < mark.bottom() && mark.y < well.bottom() && well.right() > mark.x - 16.0 {
                well = Rect::span(well.x, mark.x - 16.0, well.y, well.bottom());
            }
            lemon::plug_well(ui.c, well, 6.0);
            if !hint.is_empty() {
                let hint = fitted(ui.c, HINT, hint, well.w - 16.0);
                ui.c.text_clip(HINT, well.x + 8.0, (well.cy() - lh / 2.0).round(), well.w - 16.0, brand::TEXT, &hint);
            }
        }
        (None, Some(d)) if !hint.is_empty() => {
            let hint = fitted(ui.c, HINT, hint, d.r.w - 20.0);
            let w = ui.c.text_width(HINT, &hint) + 12.0;
            let r = Rect::new(d.r.x + 4.0, d.r.y + 4.0, w, lh + 6.0);
            ui.c.fill_rrect(r, 4.0, plug::WELL.with_alpha(220));
            ui.c.text_clip(HINT, r.x + 6.0, r.y + 3.0, r.w - 12.0, brand::TEXT, &hint);
        }
        _ => {}
    }
    ui.hits
}

/// A card's heading (as Lemon Delay's): letter-spaced caps centred on a hairline rule at `y`, the rule stopping 7 px
/// short of the text (none where the card is too narrow for it).
fn heading(ui: &mut Ui, x0: f32, x1: f32, y: f32, s: &str) {
    let lh = ui.c.line_height(HEADING);
    let w = lemon::spaced_width(ui.c, HEADING, s, 2.0);
    let tx = ((x0 + x1 + 1.0) / 2.0 - w / 2.0).round();
    lemon::spaced(ui.c, HEADING, tx, (y - lh / 2.0).round(), ui.heading, s, 2.0);
    // Whether the card has room for the rule goes by the text's width at 1x (text widths differ a little with the
    // scale), so the rule is there at every scale or at none.
    let old = ui.c.rescale(1.0);
    let w1 = lemon::spaced_width(ui.c, HEADING, s, 2.0);
    ui.c.unscale(old);
    if ((x0 + x1 + 1.0) / 2.0 - w1 / 2.0).round() - 7.0 > x0 + 8.0 {
        ui.c.fill_rect(Rect::span(x0 + 4.0, tx - 7.0, y, y + 1.0), RULE);
        ui.c.fill_rect(Rect::span((tx + w + 6.0).round(), x1 - 4.0, y, y + 1.0), RULE);
    }
}

/// 预设按钮：第一张卡片的顶部一排（一行放不下就换行），一个预设一个按钮；当前值与某个预设完全一致时它点亮
/// （走 `plug_button` 的 `on`），点一下由编辑器的逻辑（`editor::Logic`）把值写进状态。
fn preset_buttons(ui: &mut Ui, spec: &Spec) {
    let Some(card) = spec.cards.first() else { return };
    if spec.presets.is_empty() {
        return;
    }
    let lh = ui.c.line_height(LABEL);
    let (left, limit) = (card.x0 + 8.0, card.x1 - 8.0);
    let (mut x, mut y) = (left, card.y0 + 8.0);
    for (i, (name, values)) in spec.presets.iter().enumerate() {
        let w = (ui.c.text_width(LABEL, name) + 12.0).round();
        // 这一行放不下就换行（第一列不换，否则窄卡片会死循环）。
        if x + w > limit && x > left {
            x = left;
            y += PRESET_ROW;
        }
        let r = Rect::new(x, y, w.min(limit - left), PRESET_H);
        let target = Target::Preset(i);
        // 当前值与预设逐项相同才点亮；条数对不上说明预设没写全，一律不算。
        let on = values.len() == spec.settings.len()
            && values.iter().enumerate().all(|(k, &v)| (ui.m.plain(spec.settings[k].id).round() as i32) == v);
        let st = ui.state(r, &target).with_on(on);
        let ink = lemon::plug_button(ui.c, r, 4.0, st);
        let tw = ui.c.text_width(LABEL, name);
        ui.c.text_clip(LABEL, (r.cx() - tw / 2.0).round(), (r.cy() - lh / 2.0).round(), r.w - 6.0, ink, name);
        ui.hit(r, target);
        x += w + 4.0;
    }
}

/// A pith dial of radius `r` (hit area 3 px around it), caption (or the value text) under it.
fn knob(ui: &mut Ui, id: &str, cx: f32, cy: f32, r: f32, cap: &str, bipolar: bool) {
    let target = Target::Knob(id.into());
    let hr = Rect::new(cx - r - 3.0, cy - r - 3.0, 2.0 * r + 6.0, 2.0 * r + 6.0);
    let st = ui.state(hr, &target);
    lemon::dial(ui.c, cx, cy, r, if r > SMALL { 3.2 } else { 2.8 }, ui.m.norm(id), bipolar, ui.accent, st);
    if cap.is_empty() {
        let lh = ui.c.line_height(LABEL);
        let text = ui.m.text(id);
        ui.c.text_center(LABEL, Rect::new(cx - 50.0, cy + r + 6.0, 100.0, lh), ui.accent, &text);
    } else {
        inst::caption(ui.c, ui.t, cx, cy + r + 7.0, cap, false);
    }
    ui.hit(hr, target);
}

/// A radio list (as the original's): one row per position from `top` (the first is the range's minimum), a toggle
/// lit lemon on the chosen one and the name beside it, in lemon when chosen.
fn choices(ui: &mut Ui, id: &str, x: f32, top: f32, min: i32, names: &[&str]) {
    let chosen = ui.m.plain(id).round() as i32;
    let lh = ui.c.line_height(LABEL);
    for (i, name) in names.iter().enumerate() {
        let v = min + i as i32;
        let target = Target::Choice(id.into(), v);
        let y = top + 16.0 * i as f32;
        let w = ui.c.text_width(LABEL, name);
        let r = Rect::span(x - 2.0, (x + 20.0 + w).ceil(), y, y + 15.0);
        let st = ui.state(r, &target);
        lemon::toggle(ui.c, x + 6.0, y + 7.5, chosen == v, st);
        let ink = if chosen == v { ui.accent } else if st.hover { brand::TEXT } else { plug::DIM };
        ui.c.text(LABEL, x + 17.0, (y + 7.5 - lh / 2.0).round(), ink, name);
        ui.hit(r, target);
    }
}

/// 一排横向分段按钮（Gridline 的 Type / Slope / Mode 条）：从范围的最小值起一格一档，选中的那格用强调色填底、
/// 名字写成深色，其余的暗色轨道配灰字；点哪格就选哪档（命中区就是整格）。
fn segments(ui: &mut Ui, id: &str, r: Rect, min: i32, names: &[&str]) {
    ui.c.fill_rrect(r, 5.0, plug::TRACK);
    ui.c.stroke_rrect(r.inset(0.5), 5.0, 1.0, plug::PANEL_LINE);
    if names.is_empty() {
        return;
    }
    let chosen = ui.m.plain(id).round() as i32;
    let lh = ui.c.line_height(SEGMENT);
    let w = r.w / names.len() as f32;
    for (i, name) in names.iter().enumerate() {
        let v = min + i as i32;
        let cell = Rect::new(r.x + i as f32 * w, r.y, w, r.h);
        let target = Target::Choice(id.into(), v);
        let st = ui.state(cell, &target);
        if chosen == v {
            ui.c.fill_rrect(cell.inset(1.5), 4.0, ui.accent);
        }
        let ink = if chosen == v { SEGMENT_INK } else if st.hover { brand::TEXT } else { plug::DIM };
        let tw = ui.c.text_width(SEGMENT, name);
        ui.c.text_clip(SEGMENT, (cell.cx() - tw / 2.0).round(), (cell.cy() - lh / 2.0).round(), cell.w - 4.0, ink, name);
        ui.hit(cell, target);
    }
}

/// A fader (as Lemon Reverb's): a slot over `top..bot`, ticks at `marks`, a fill in `col` up to the handle (from the
/// middle when `bipolar`), `label` over it in `col`.
#[allow(clippy::too_many_arguments)]
fn fader(ui: &mut Ui, id: &str, x: f32, top: f32, bot: f32, label: &str, col: Color, bipolar: bool, marks: &[f32]) {
    let target = Target::Fader(id.into(), bot - top);
    let hr = Rect::new(x - 11.0, top - 8.0, 22.0, bot - top + 16.0);
    let st = ui.state(hr, &target);
    keq::slot(ui.c, Rect::new(x - 3.0, top - 4.0, 6.0, bot - top + 8.0), st);
    let at = |n: f32| bot - (bot - top) * n.clamp(0.0, 1.0);
    for &n in marks {
        let y = at(n).round();
        ui.c.fill_rect(Rect::new(x - 9.0, y, 3.0, 1.0), plug::FAINT);
        ui.c.fill_rect(Rect::new(x + 6.0, y, 3.0, 1.0), plug::FAINT);
    }
    let y = at(ui.m.norm(id));
    let from = if bipolar { at(0.5) } else { bot };
    if (from - y).abs() > 1.0 {
        ui.c.fill_rrect(Rect::span(x - 1.0, x + 1.0, y.min(from), y.max(from)), 1.0, col.with_alpha(190));
    }
    keq::handle(ui.c, x, y.round(), col, st);
    let lh = ui.c.line_height(LABEL);
    ui.c.text_center(LABEL, Rect::new(x - 12.0, top - 10.0 - lh, 24.0, lh), col, label);
    ui.hit(hr, target);
}

/// An envelope shape button (as the original's): a raised button showing a rise, a hold and a fall, the rise sharper
/// for the lower values; a click steps to the next value (back to the first after the last).
fn shape(ui: &mut Ui, id: &str, cx: f32, cy: f32, (lo, hi): (i32, i32)) {
    let v = ui.m.plain(id).round() as i32;
    let next = if v >= hi || v < lo { lo } else { v + 1 };
    let target = Target::Choice(id.into(), next);
    let r = Rect::new(cx - 20.0, cy - 10.0, 40.0, 20.0);
    let st = ui.state(r, &target);
    lemon::plug_button(ui.c, r, 5.0, st);
    let n = if hi > lo { (v - lo).clamp(0, hi - lo) as f32 / (hi - lo) as f32 } else { 0.0 };
    // The rise's curve: t^p, p from 0.35 (sharp) to 2.8 (slow); the fall mirrors it.
    let p = 0.35 * 8.0f32.powf(n);
    let (x0, x1, y0, y1) = (cx - 13.0, cx + 13.0, cy + 5.0, cy - 5.0);
    let mut pts = Vec::new();
    for i in 0..=10 {
        let t = i as f32 / 10.0;
        pts.push((x0 + 9.0 * t, y0 + (y1 - y0) * t.powf(p)));
    }
    for i in 0..=10 {
        let t = i as f32 / 10.0;
        pts.push((x1 - 9.0 + 9.0 * t, y1 + (y0 - y1) * t.powf(1.0 / p)));
    }
    ui.c.polyline(&pts, 1.5, ui.accent);
    ui.hit(r, target);
}

/// A tile of a grid (Lemon Chorus's, as the original's): a card, a small dial at the left, the caption on a field at
/// the top right and the value text under it. The whole tile turns the dial.
fn tile(ui: &mut Ui, id: &str, r: Rect, caption: &str) {
    lemon::plug_panel(ui.c, r);
    let rad = ((r.h - 14.0) / 2.0).min(17.0);
    let (cx, cy) = (r.x + 8.0 + rad, r.cy());
    let target = Target::Knob(id.into());
    let hr = Rect::span(r.x + 2.0, r.right() - 2.0, r.y + 2.0, r.bottom() - 2.0);
    let st = ui.state(hr, &target);
    lemon::dial(ui.c, cx, cy, rad, 2.8, ui.m.norm(id), false, ui.accent, st);
    let x = cx + rad + 10.0;
    let band = Rect::span(x, r.right() - 7.0, r.y + 6.0, r.y + 21.0);
    lemon::field(ui.c, band, State::NORMAL);
    let lh = ui.c.line_height(LABEL);
    let w = lemon::spaced_width(ui.c, LABEL, caption, 1.0);
    lemon::spaced(ui.c, LABEL, (band.cx() - w / 2.0).round(), (band.cy() - lh / 2.0).round(), plug::DIM, caption, 1.0);
    let text = ui.m.text(id);
    let vh = ui.c.line_height(VALUE);
    ui.c.text_clip(VALUE, x + 4.0, (r.bottom() - 13.0 - vh / 2.0).round(), band.w - 4.0, brand::TEXT, &text);
    ui.hit(hr, target);
}

/// A text field: the text in a field (clipped at its right end), the status under it in the caption's grey. A click
/// types the text in.
fn text_field(ui: &mut Ui, id: &str, r: Rect, text: &str, status: &str) {
    let target = Target::Text(id.into());
    let st = ui.state(r, &target);
    lemon::field(ui.c, r, st);
    let vh = ui.c.line_height(VALUE);
    ui.c.text_clip(VALUE, r.x + 8.0, (r.cy() - vh / 2.0).round(), r.w - 16.0, brand::TEXT, text);
    let status = fitted(ui.c, LABEL, status, r.w - 4.0);
    ui.c.text_clip(LABEL, r.x + 2.0, r.bottom() + 7.0, r.w - 4.0, plug::DIM, &status);
    ui.hit(r, target);
}

/// `s` as it fits in `max_w` px of `f`: when it is wider, cut after a whole character and ended with "…" (never cut
/// through a glyph).
pub(crate) fn fitted(c: &mut Canvas, f: Font, s: &str, max_w: f32) -> String {
    if s.is_empty() || c.text_width(f, s) <= max_w {
        return s.to_string();
    }
    // `n` characters and the ellipsis; the most that fit (a binary search: the width grows with them).
    let ends: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    let cut = |n: usize| format!("{}…", s[..ends[n]].trim_end());
    let (mut lo, mut hi) = (0, ends.len() - 1);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if c.text_width(f, &cut(mid)) <= max_w { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

/// The wordmark (as Lemon Delay's): the lemon mark and "LEMON" in lemon beside the effect's name in large grey
/// capitals, or LEMON over the name (`stacked`), placed by the spec's [`Mark`]; returns where it is.
fn logo(ui: &mut Ui, spec: &Spec) -> Rect {
    let Mark { x, y, anchor, stacked } = spec.mark;
    let ws = lemon::spaced_width(ui.c, MARK_SMALL, "LEMON", 2.5);
    let (lh_b, lh_s) = (ui.c.line_height(MARK_BIG), ui.c.line_height(MARK_SMALL));
    if stacked {
        // The mark and LEMON centred over the name.
        let (wn, wl) = (lemon::spaced_width(ui.c, MARK_BIG, spec.word, 2.0), 14.0 + ws);
        let w = wn.max(wl);
        let left = (x - w * anchor).round();
        let lx = (left + (w - wl) / 2.0).round();
        lemon::lemon_mark(ui.c, lx + 5.0, y + lh_s / 2.0, 4.0, brand::MAIN);
        lemon::spaced(ui.c, MARK_SMALL, lx + 14.0, y, brand::MAIN, "LEMON", 2.5);
        lemon::spaced(ui.c, MARK_BIG, (left + (w - wn) / 2.0).round(), y + lh_s - 2.0, plug::WORDMARK, spec.word, 2.0);
        let r = Rect::span(left - 2.0, left + w + 2.0, y - 2.0, y + lh_s + lh_b - 2.0);
        ui.hit(r, Target::Logo);
        return r;
    }
    let wb = lemon::spaced_width(ui.c, MARK_BIG, spec.word, 2.0);
    let total = 14.0 + ws + 8.0 + wb;
    let left = (x - total * anchor).round();
    let right = left + total;
    let bx = (right - wb).round();
    lemon::spaced(ui.c, MARK_BIG, bx, (y - lh_b / 2.0).round(), plug::WORDMARK, spec.word, 2.0);
    let sx = (bx - 8.0 - ws).round();
    lemon::spaced(ui.c, MARK_SMALL, sx, (y - lh_s / 2.0).round() + 1.0, brand::MAIN, "LEMON", 2.5);
    lemon::lemon_mark(ui.c, left + 5.0, y, 4.0, brand::MAIN);
    let r = Rect::span(left - 2.0, right, y - 12.0, y + 12.0);
    ui.hit(r, Target::Logo);
    r
}

// ---------------------------------------------------------------------------------------------------------------
// Pieces the displays share

/// A transfer curve in a well: `f` maps input to output; the input runs over `-x_max..x_max` across, the output over
/// `-y_max..y_max` up (clipped to the well). Axes through the centre, and dim lines at full scale (±1 out).
pub fn transfer(c: &mut Canvas, r: Rect, x_max: f32, y_max: f32, f: impl Fn(f32) -> f32) {
    let (cx, cy) = (r.cx(), r.cy());
    let (hw, hh) = (r.w / 2.0 - 6.0, r.h / 2.0 - 6.0);
    c.fill_rect(Rect::new(r.x + 6.0, cy.round(), r.w - 12.0, 1.0), plug::GRID);
    c.fill_rect(Rect::new(cx.round(), r.y + 6.0, 1.0, r.h - 12.0), plug::GRID);
    for s in [-1.0f32, 1.0] {
        let y = (cy - s / y_max * hh).round();
        if (y - cy).abs() < hh {
            c.fill_rect(Rect::new(r.x + 6.0, y, r.w - 12.0, 1.0), plug::GRID);
        }
        let x = (cx + s / x_max * hw).round();
        if (x - cx).abs() < hw {
            c.fill_rect(Rect::new(x, r.y + 6.0, 1.0, r.h - 12.0), plug::GRID);
        }
    }
    let n = (r.w - 12.0).max(2.0) as usize;
    let pts: Vec<(f32, f32)> = (0..=n)
        .map(|i| {
            let x = (i as f32 / n as f32 * 2.0 - 1.0) * x_max;
            let y = f(x);
            let y = if y.is_finite() { y.clamp(-y_max, y_max) } else { 0.0 };
            (cx + x / x_max * hw, cy - y / y_max * hh)
        })
        .collect();
    c.polyline(&pts, 1.5, brand::MAIN);
}

/// Two output meters side by side (L and R) for `left` and `right` as levels: a slim bar from the bottom of its slot
/// for each, full height at `top` (a level above it fills the bar; a negative one, an inverted output, is grey), a
/// tick at unity across both.
pub fn level_bars(c: &mut Canvas, r: Rect, left: f32, right: f32, top: f32) {
    const BAR: f32 = 14.0;
    // 26 px apart, closer in a narrow well.
    let gap = (r.w - 2.0 * BAR - 28.0).clamp(10.0, 26.0);
    let (y0, y1) = (r.y + 9.0, r.y + r.h - 22.0);
    let x0 = (r.cx() - BAR - gap / 2.0).round();
    let lh = c.line_height(LABEL);
    let unity = (y1 - (y1 - y0) / top).round();
    c.fill_rect(Rect::span(x0 - 8.0, x0 + 2.0 * BAR + gap + 8.0, unity, unity + 1.0), plug::TICK);
    for (i, (v, name)) in [(left, "L"), (right, "R")].into_iter().enumerate() {
        let x = x0 + i as f32 * (BAR + gap);
        c.fill_rrect(Rect::span(x, x + BAR, y0, y1), 3.0, plug::TRACK);
        let h = ((y1 - y0) * (v.abs() / top).clamp(0.0, 1.0)).round();
        if h > 0.0 {
            let col = if v < 0.0 { plug::FAINT } else { brand::MAIN };
            c.fill_rrect(Rect::span(x, x + BAR, y1 - h, y1), 3.0, col);
        }
        c.text_center(LABEL, Rect::new(x - 8.0, y1 + 4.0, BAR + 16.0, lh), plug::DIM, name);
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Hints (spec §3)

/// A setting's hint name.
pub fn name(spec: &Spec, id: &str) -> String {
    spec.index(id).map_or_else(|| id.to_string(), |k| spec.settings[k].name.to_string())
}

/// The hint line for a target.
pub fn hint(spec: &Spec, t: &Target, m: &dyn Model) -> String {
    match t {
        Target::Logo => spec.name.into(),
        Target::Preset(n) => spec.presets.get(*n).map_or_else(String::new, |(name, _)| format!("Preset: {name}")),
        t => format!("{}: {}", name(spec, t.id()), m.text(t.id())),
    }
}
