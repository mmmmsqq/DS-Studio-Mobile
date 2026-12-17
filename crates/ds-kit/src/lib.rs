// Copyright (C) 2026 ItsAlphaNeon
// SPDX-License-Identifier: GPL-3.0-or-later
// This file is part of Lemon Studio: https://github.com/ItsAlphaNeon/Lemon-Studio

//! Lemon Studio's small effects as VST3 / CLAP plugins (nih-plug): Lemon Soft Clipper, Lemon Fast Distortion, Lemon
//! Balance, Lemon Stereo Enhancer, Lemon Transient Processor, Lemon Chorus, Lemon Stereo Shaper, Lemon Filter, Lemon
//! Flanger and Lemon Phaser (and the settings and editors of the controllers, Lemon Peak Controller's
//! [`peak_controller`] and Lemon Formula Controller's [`formula_controller`], with the ticks they share, [`ticks`], and
//! Lemon Vocoder's, [`vocoder`]).
//! Each is a handful of settings over a sound of `os_engine::effects`, so they share everything but their
//! description: the plugin, its parameters and saved state ([`params`]), the Pith editor ([`editor`], [`view`]). A
//! description ([`Spec`]) gives the settings, their value texts, the editor's cards and controls, and the sound. The
//! plugin modules (`plugins/lemon-soft-clipper` and the others) export one each.
//!
// spec: plugins/lemon-small-effects.md (§1 how they are built, §5 parameters and state), the plugin pages
// (plugins/lemon-soft-clipper.md, lemon-fast-distortion.md, lemon-balance.md, lemon-stereo-enhancer.md,
// lemon-transient-processor.md, lemon-chorus.md, lemon-stereo-shaper.md, lemon-filter.md, lemon-flanger.md,
// lemon-phaser.md), plugins/plugin-formats.md
#![allow(semicolon_in_expressions_from_non_local_macros)]

pub mod balance;
pub mod chorus;
#[cfg(feature = "editor")]
pub mod editor;
pub mod fast_distortion;
pub mod filter;
pub mod flanger;
pub mod formula_controller;
pub mod params;
pub mod peak_controller;
pub mod phaser;
pub mod soft_clipper;
pub mod stereo_enhancer;
pub mod stereo_shaper;
pub mod ticks;
pub mod transient_processor;
pub mod view;
pub mod vocoder;

use std::marker::PhantomData;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use nih_plug::prelude::*;
use os_ui::{Canvas, Color, Rect};

use params::FxParams;

/// The most settings an effect here has (DS KSHMR Reverb needs 21; the array is fixed-size and tiny).
pub const MAX: usize = 32;

/// One setting: the original's saved state holds it as int `k` (its place in [`Spec::settings`], unless
/// [`Spec::fields`] maps it).
pub struct Setting {
    /// The parameter's id (host automation and saved sessions).
    pub id: &'static str,
    /// The name hosts and the hint show.
    pub name: &'static str,
    /// The stored range, also the knob's.
    pub range: (i32, i32),
    /// A new instance's value.
    pub start: i32,
    /// Where a drag lands when it comes near and a wheel step stops (the centre of a bipolar knob, unity gain).
    pub magnet: Option<i32>,
}

/// A control of the editor.
pub enum Control {
    /// A Pith dial of radius `r` centred at (`cx`, `cy`), its caption under it (the value text, in lemon, when the
    /// caption is empty).
    Knob { id: &'static str, cx: f32, cy: f32, r: f32, caption: &'static str, bipolar: bool },
    /// A radio list: one row per value from the range's minimum, 16 px apart from `top`, a toggle at `x` and the name
    /// beside it.
    Choice { id: &'static str, x: f32, top: f32, names: &'static [&'static str] },
    /// 一排横向分段按钮（Gridline 那种 Type / Slope / Mode 条）：从 `y` 起高 18 px，`x0..x1` 均分，档位从范围的
    /// 最小值开始，选中的那格用强调色填底、名字写成深色，其余是暗色轨道上的灰字。点哪格就选哪档。
    Segments { id: &'static str, x0: f32, x1: f32, y: f32, names: &'static [&'static str] },
    /// A vertical fader over `top..bot` at `x`, its fill in `col` from the bottom (from the middle when `bipolar`),
    /// `label` over it and ticks at `marks` (normalised).
    Fader { id: &'static str, x: f32, top: f32, bot: f32, label: &'static str, col: Color, bipolar: bool, marks: &'static [f32] },
    /// A button centred at (`cx`, `cy`) that shows the value's envelope shape; a click steps to the next value.
    Shape { id: &'static str, cx: f32, cy: f32 },
    /// A tile (Lemon Chorus's grid): its own card over `x0..x1`, `y0..y1`, a small dial at the left, the caption in a
    /// field at the top right and the value text under it.
    Tile { id: &'static str, x0: f32, y0: f32, x1: f32, y1: f32, caption: &'static str },
    /// A line of text kept in the saved state, not a parameter (Lemon Formula Controller's formula): a field over
    /// `x0..x1`, `y0..y1` showing the text, a status line under it. `show` reads the text and the status from the saved
    /// state, `edit` gives the saved state with a typed text. A click opens the type-in box on it.
    Text { id: &'static str, x0: f32, y0: f32, x1: f32, y1: f32, show: fn(&[u8]) -> (String, String), edit: fn(&[u8], &str) -> Vec<u8> },
}

impl Control {
    pub fn id(&self) -> &'static str {
        match self {
            Control::Knob { id, .. }
            | Control::Choice { id, .. }
            | Control::Segments { id, .. }
            | Control::Fader { id, .. }
            | Control::Shape { id, .. }
            | Control::Tile { id, .. }
            | Control::Text { id, .. } => id,
        }
    }
}

/// Where the wordmark goes: the lemon mark and LEMON beside the name on one line centred at `y`, or (`stacked`) LEMON
/// over the name, its top at `y`. `anchor` is the share of its width left of `x` (1 = right edge on `x`).
pub struct Mark {
    pub x: f32,
    pub y: f32,
    pub anchor: f32,
    pub stacked: bool,
}

/// An outlined card under a ruled heading (no heading when it is empty).
pub struct Card {
    pub x0: f32,
    pub x1: f32,
    pub y0: f32,
    pub y1: f32,
    pub heading: &'static str,
}

/// A well that pictures the settings (a transfer curve, the output balance).
pub struct Display {
    pub r: Rect,
    pub draw: fn(&mut Canvas, Rect, &[i32]),
}

/// 音频线程写入、编辑器读取的电平（GR / 输入 / 输出 / 三段各自），值以 f32 的 bit 存 u32。
///
/// * `gr`：这一块的增益衰减，单位 dB，正数（0 表示没压）；
/// * `input` / `output`：这一块左右声道的峰值，单位 dBFS（-90 兜底，静音不会算出 -inf）；
/// * `band_gr`：低 / 中 / 高三段各自的增益衰减，单位 dB，正数（多段压缩器用，单段压缩器不用写）；
/// * `band_in`：低 / 中 / 高三段各自的输入电平，单位 dBFS。
///
/// 音频线程每块写一次、编辑器每帧读一次，两边不必严格同步，所以用 `Relaxed`。旧的 `set` / `get` 仍然只管
/// `gr` / `input` / `output`（`ds-1176-nx` 与 13 个旧插件都只用它们），三段的 `set_bands` / `bands` 是另加的一路。
pub struct Meters {
    pub gr: AtomicU32,
    pub input: AtomicU32,
    pub output: AtomicU32,
    /// 三段各自的增益衰减（dB，正数）：低/中/高。
    pub band_gr: [AtomicU32; 3],
    /// 三段各自的输入电平（dBFS）。
    pub band_in: [AtomicU32; 3],
}

impl Meters {
    /// 全零（输入 / 输出按 -90 dBFS）的新电平。
    ///
    /// `AtomicU32` 不是 `Copy`，数组没法用 `[AtomicU32::new(0); 3]` 初始化：每格写一个 inline const 块。
    pub fn new() -> Self {
        Self {
            gr: AtomicU32::new(0f32.to_bits()),
            input: AtomicU32::new(SILENT.to_bits()),
            output: AtomicU32::new(SILENT.to_bits()),
            band_gr: [const { AtomicU32::new(0) }; 3],
            band_in: [const { AtomicU32::new(SILENT.to_bits()) }; 3],
        }
    }

    /// 写入三个值（音频线程）。
    pub fn set(&self, gr: f32, input: f32, output: f32) {
        self.gr.store(gr.to_bits(), Ordering::Relaxed);
        self.input.store(input.to_bits(), Ordering::Relaxed);
        self.output.store(output.to_bits(), Ordering::Relaxed);
    }

    /// 读出三个值（编辑器）。
    pub fn get(&self) -> (f32, f32, f32) {
        let v = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        (v(&self.gr), v(&self.input), v(&self.output))
    }

    /// 写入三段的增益衰减与输入电平（音频线程，多段压缩器每块调一次）。
    pub fn set_bands(&self, gr: [f32; 3], input: [f32; 3]) {
        for (a, v) in self.band_gr.iter().zip(gr) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
        for (a, v) in self.band_in.iter().zip(input) {
            a.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// 读出三段的增益衰减与输入电平（编辑器）。
    pub fn bands(&self) -> ([f32; 3], [f32; 3]) {
        let read = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        (std::array::from_fn(|i| read(&self.band_gr[i])), std::array::from_fn(|i| read(&self.band_in[i])))
    }
}

impl Default for Meters {
    fn default() -> Self {
        Meters::new()
    }
}

/// 一块的实时电平快照：编辑器绘制时交给 [`Spec::paint`]，一次读全（单段的三值 + 三段的各三值）。
///
/// 单位同 [`Meters`]：增益衰减是 dB 正数，电平是 dBFS（静音为 [`SILENT`]）。没有用三段的效果，`band_*` 保持
/// 零 / 静音，画表的插件不看它们就行。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Levels {
    pub gr: f32,
    pub input: f32,
    pub output: f32,
    pub band_gr: [f32; 3],
    pub band_in: [f32; 3],
}

impl Levels {
    /// 从共享电平里读一份快照。
    pub fn from_meters(meters: &Meters) -> Self {
        let (gr, input, output) = meters.get();
        let (band_gr, band_in) = meters.bands();
        Self { gr, input, output, band_gr, band_in }
    }

    /// 没有声音、没有压缩的一份：绘制测试与初始帧用。
    pub fn silent() -> Self {
        Self { gr: 0.0, input: SILENT, output: SILENT, band_gr: [0.0; 3], band_in: [SILENT; 3] }
    }
}

impl Default for Levels {
    fn default() -> Self {
        Self::silent()
    }
}

/// 电平表上静音的底（dBFS）：低于它一律记作它，免得 dB 计算出现 -inf。
pub const SILENT: f32 = -90.0;

/// The sound of an effect, made for a sample rate from the settings in the original's order.
pub trait Sound: Send {
    /// New settings: they act from this block on (gains glide where the original's do).
    fn set(&mut self, v: &[i32]);
    fn set_sample_rate(&mut self, rate: u32);
    /// Forgets what the sound holds (a delay line), as at the start of a song.
    fn reset(&mut self);
    fn process(&mut self, left: &mut [f32], right: &mut [f32]);
    /// 音频线程写电平的通道（编辑器读它），默认什么也不做：不需要电平的效果不必实现。
    fn set_meters(&mut self, _meters: Arc<Meters>) {}
}

/// Everything that makes one of the effects.
pub struct Spec {
    /// "Lemon Soft Clipper": the plugin's name.
    pub name: &'static str,
    /// The wordmark's word: "SOFT CLIPPER".
    pub word: &'static str,
    /// The About menu's line: "Lemon Studio's soft clipper".
    pub about: &'static str,
    /// The settings in the original's saved order.
    pub settings: &'static [Setting],
    /// The version the original's saved state starts with (an int before the settings), if it has one. A stored
    /// state with a higher version is not read (spec §5), unless `any_version`.
    pub version: Option<i32>,
    /// Every version of the saved state is read the same way (Fruity Stereo Shaper's).
    pub any_version: bool,
    /// The int (after the version) each setting is, when that is not its place: an int left out is kept as stored
    /// (Lemon Stereo Shaper leaves out the difference output); [`params::BYTE`] for a switch stored in the byte after
    /// the ints (Lemon Filter's Center). Empty: setting k is int k.
    pub fields: &'static [usize],
    /// The bytes a new instance's saved state has after the settings (kept as stored otherwise).
    pub tail: &'static [u8],
    /// A new instance's whole saved state, when the description makes it (Vocodex's, with its curves and the ints no
    /// setting covers); `None`: the version, the settings' starts and the tail.
    pub blank: Option<fn() -> Vec<u8>>,
    /// Where the settings' ints start in a stored state, for a state whose part before them varies in length
    /// (Vocodex's curves): `None` from it when the state cannot be read. `None` here: right after the version.
    pub locate: Option<fn(&[u8]) -> Option<usize>>,
    /// Editor size in logical pixels.
    pub size: (u32, u32),
    pub cards: &'static [Card],
    pub controls: &'static [Control],
    pub display: Option<Display>,
    pub mark: Mark,
    /// The hint well (`None`: the hint goes in the display's top-left corner); on the wordmark's line it stops 16 px
    /// short of it.
    pub hint: Option<Rect>,
    /// Captions that belong to no control: (centre x, top, text).
    pub labels: &'static [(f32, f32, &'static str)],
    /// A setting's value text.
    pub text: fn(usize, i32) -> String,
    /// A typed value for a setting.
    pub parse: fn(usize, &str) -> Option<i32>,
    pub sound: fn(u32, &[i32]) -> Box<dyn Sound>,
    /// 自定义绘制：拿到画布、区域、当前参数值与实时电平快照 [`Levels`]（单段三值 + 三段各三值，单位见
    /// [`Meters`]），可画表、曲线、文字。
    ///
    /// 画在卡片 / 控件 / 显示之后、提示与字标之前；`Rect` 是 `display` 的区域，没有 `display` 时是整个面板
    /// （插件自己按面板尺寸算位置）。参数值是和旋钮显示一致的那一份。
    pub paint: Option<fn(&mut Canvas, Rect, &[i32], Levels)>,
    /// 自定义背景：在卡片、控件之前绘制整个面板的底色（例如浅色渐变）。None = 沿用主题深色。
    ///
    /// 拿到画布和整个面板的矩形（`0, 0, size.0, size.1`），画什么由插件决定；卡片与控件都压在它上面。
    pub backdrop: Option<fn(&mut Canvas, Rect)>,
    /// 强调色（旋钮弧线、标题）。None = 主题默认色。
    ///
    /// 换掉的是原来用柠檬黄的地方：旋钮的弧线、旋钮下面（caption 为空时）的数值、单选列表选中的名字、
    /// 卡片 heading。底色、卡片、井、按钮这些结构色不跟着变。
    pub accent: Option<Color>,
    /// 是否画右下角 LEMON 水印。false 时不画。
    ///
    /// 不画的时候连它的点击区（About 菜单）也一起没有，免得留一块看不见的按钮。
    pub brand: bool,
    /// 预设：名字 + 每个设置的整数值（顺序同 `settings`，条数应与 `settings` 相同）。
    ///
    /// 编辑器在第一张卡片的顶部画一排按钮（一行放不下就换行），点一下就把这些值写进状态（走参数的正常
    /// 编辑路径，宿主和声音都会收到）；当前值与某个预设完全一致时，那个按钮点亮。空的：不画按钮。
    pub presets: &'static [(&'static str, &'static [i32])],
    /// The sound rings on after the input stops (a delay line).
    pub rings: bool,
}

impl Spec {
    /// Setting index of an id.
    pub fn index(&self, id: &str) -> Option<usize> {
        self.settings.iter().position(|s| s.id == id)
    }

    /// The settings a new instance starts on.
    pub fn start(&self) -> Vec<i32> {
        self.settings.iter().map(|s| s.start).collect()
    }
}

/// What makes a plugin type of one of the effects: its description and its ids.
pub trait Kind: 'static + Send + Sync {
    const SPEC: &'static Spec;
    const CLAP_ID: &'static str;
    const CLAP_DESCRIPTION: &'static str;
    const CLAP_FEATURES: &'static [ClapFeature];
    const VST3_CLASS_ID: [u8; 16];
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory];
}

/// What the audio thread and the editor share.
pub struct Shared {
    pub rate: AtomicU32,
    /// Set while an editor is open.
    pub editor_open: AtomicBool,
    /// 实时电平：音频线程写，编辑器读。
    pub meters: Arc<Meters>,
}

impl Default for Shared {
    fn default() -> Self {
        Shared { rate: AtomicU32::new(44100), editor_open: AtomicBool::new(false), meters: Arc::new(Meters::new()) }
    }
}

/// One of the effects as a plugin.
pub struct SmallFx<K: Kind> {
    params: Arc<FxParams>,
    shared: Arc<Shared>,
    /// Made in `initialize` (for the sample rate).
    dsp: Option<Box<dyn Sound>>,
    raw: Vec<u8>,
    raw_seen: u64,
    kind: PhantomData<K>,
}

impl<K: Kind> Default for SmallFx<K> {
    fn default() -> Self {
        SmallFx {
            params: Arc::new(FxParams::new(K::SPEC)),
            shared: Arc::new(Shared::default()),
            dsp: None,
            raw: params::default_state(K::SPEC),
            raw_seen: u64::MAX,
            kind: PhantomData,
        }
    }
}

impl<K: Kind> SmallFx<K> {
    /// The saved state's copy (never blocks: keeps the last one while the editor writes).
    fn read_raw(&mut self) {
        let v = self.params.raw_version.load(Ordering::Acquire);
        if v == self.raw_seen {
            return;
        }
        if let Ok(b) = self.params.raw.try_read() {
            self.raw.clone_from(&b);
            self.raw_seen = v;
        }
    }

    /// The settings the sound plays (the first `n` values; no allocation).
    fn settings(&mut self) -> [i32; MAX] {
        self.read_raw();
        self.params.settings(&self.raw)
    }
}

impl<K: Kind> Plugin for SmallFx<K> {
    const NAME: &'static str = K::SPEC.name;
    const VENDOR: &'static str = "Lemon Studio";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] =
        &[AudioIOLayout { main_input_channels: NonZeroU32::new(2), main_output_channels: NonZeroU32::new(2), ..AudioIOLayout::const_default() }];
    const SAMPLE_ACCURATE_AUTOMATION: bool = false;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    #[cfg(feature = "editor")]
    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        Some(Box::new(editor::FxEditor::new(K::SPEC, self.params.clone(), self.shared.clone())))
    }

    fn initialize(&mut self, _layout: &AudioIOLayout, config: &BufferConfig, _ctx: &mut impl InitContext<Self>) -> bool {
        let rate = config.sample_rate.round() as u32;
        self.shared.rate.store(rate, Ordering::Relaxed);
        self.raw_seen = u64::MAX;
        let s = self.settings();
        let v = &s[..K::SPEC.settings.len()];
        // 编辑器读的电平和声音是同一个 `Meters`（每次 `initialize` 都重新交一次，声音重建了也一样）。
        let meters = self.shared.meters.clone();
        if self.dsp.is_none() {
            self.dsp = Some((K::SPEC.sound)(rate, v));
        }
        if let Some(d) = &mut self.dsp {
            d.set_sample_rate(rate);
            d.set(v);
            d.set_meters(meters);
        }
        true
    }

    fn reset(&mut self) {
        if let Some(d) = &mut self.dsp {
            d.reset();
        }
    }

    fn process(&mut self, buffer: &mut Buffer, _aux: &mut AuxiliaryBuffers, _ctx: &mut impl ProcessContext<Self>) -> ProcessStatus {
        let s = self.settings();
        let Some(dsp) = &mut self.dsp else { return ProcessStatus::Normal };
        dsp.set(&s[..K::SPEC.settings.len()]);
        let out = buffer.as_slice();
        if out.len() < 2 {
            return ProcessStatus::Normal;
        }
        let (left, right) = out.split_at_mut(1);
        dsp.process(left[0], right[0]);
        if K::SPEC.rings { ProcessStatus::KeepAlive } else { ProcessStatus::Normal }
    }
}

impl<K: Kind> ClapPlugin for SmallFx<K> {
    const CLAP_ID: &'static str = K::CLAP_ID;
    const CLAP_DESCRIPTION: Option<&'static str> = Some(K::CLAP_DESCRIPTION);
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = K::CLAP_FEATURES;
}

impl<K: Kind> Vst3Plugin for SmallFx<K> {
    const VST3_CLASS_ID: [u8; 16] = K::VST3_CLASS_ID;
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = K::VST3_SUBCATEGORIES;
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const SPECS: [&Spec; 13] = [
        soft_clipper::SPEC,
        fast_distortion::SPEC,
        balance::SPEC,
        stereo_enhancer::SPEC,
        transient_processor::SPEC,
        chorus::SPEC,
        stereo_shaper::SPEC,
        filter::SPEC,
        flanger::SPEC,
        phaser::SPEC,
        peak_controller::SPEC,
        formula_controller::SPEC,
        vocoder::SPEC,
    ];

    /// 电平用 f32 的 bit 存进原子量，写进去读出来是同一份；新电平是「没压、静音」。
    #[test]
    fn meters_round_trip_their_levels() {
        let m = Meters::new();
        assert_eq!(m.get(), (0.0, SILENT, SILENT));
        m.set(7.5, -12.25, -3.0);
        assert_eq!(m.get(), (7.5, -12.25, -3.0));
        // 存的就是 f32 的 bit，不是另做编码。
        assert_eq!(m.gr.load(Ordering::Relaxed), 7.5f32.to_bits());
    }

    /// 三段是另一路：新电平里三段的 GR 是 0、输入是静音；`set_bands` / `bands` 原样往返，且不影响单段三值。
    #[test]
    fn meters_carry_three_bands_beside_the_single_meter() {
        let m = Meters::new();
        assert_eq!(m.bands(), ([0.0; 3], [SILENT; 3]));
        m.set(1.0, -6.0, -7.0);
        m.set_bands([4.0, 2.5, 0.0], [-12.0, -30.0, SILENT]);
        assert_eq!(m.bands(), ([4.0, 2.5, 0.0], [-12.0, -30.0, SILENT]));
        assert_eq!(m.get(), (1.0, -6.0, -7.0));
        // 快照一次读全，给 `Spec::paint` 用。
        let l = Levels::from_meters(&m);
        assert_eq!((l.gr, l.input, l.output), (1.0, -6.0, -7.0));
        assert_eq!(l.band_gr, [4.0, 2.5, 0.0]);
        assert_eq!(l.band_in, [-12.0, -30.0, SILENT]);
        assert_eq!(Levels::silent(), Levels { gr: 0.0, input: SILENT, output: SILENT, band_gr: [0.0; 3], band_in: [SILENT; 3] });
    }

    /// 现有的效果一个都没用上新东西：没有自定义绘制、没有预设，行为与加这两项之前一样。
    #[test]
    fn the_older_effects_use_neither_paint_nor_presets() {
        for s in SPECS {
            assert!(s.paint.is_none(), "{}", s.name);
            assert!(s.presets.is_empty(), "{}", s.name);
        }
    }

    /// 外观定制的默认值：13 个旧插件都不画自定义底色、不换强调色、照旧画 LEMON 水印，画出来与加这三项之前
    /// 完全一样。
    #[test]
    fn the_older_effects_keep_the_theme_look() {
        for s in SPECS {
            assert!(s.backdrop.is_none(), "{} 不该有自定义底色", s.name);
            assert!(s.accent.is_none(), "{} 不该换强调色", s.name);
            assert!(s.brand, "{} 应该照旧画 LEMON 水印", s.name);
        }
    }

    /// Every effect: ids unique, starts inside the ranges, a control per setting, the plugin ids distinct.
    #[test]
    fn the_effects_are_described_whole() {
        for s in SPECS {
            assert!(s.settings.len() <= MAX, "{}", s.name);
            for (k, set) in s.settings.iter().enumerate() {
                assert_eq!(s.index(set.id), Some(k), "{} {}", s.name, set.id);
                assert!((set.range.0..=set.range.1).contains(&set.start), "{} {}", s.name, set.id);
                if let Some(m) = set.magnet {
                    assert!((set.range.0..=set.range.1).contains(&m), "{} {}", s.name, set.id);
                }
                assert_eq!(s.controls.iter().filter(|c| c.id() == set.id).count(), 1, "{} {}", s.name, set.id);
                // Every value has a text, and typing it in gives a value with the same text.
                for v in set.range.0..=set.range.1 {
                    let t = (s.text)(k, v);
                    let back = (s.parse)(k, &t).unwrap_or_else(|| panic!("{} {} {v}: {t}", s.name, set.id));
                    assert_eq!((s.text)(k, back), t, "{} {} {v}", s.name, set.id);
                }
            }
            assert!(s.name.starts_with("Lemon "));
        }
        let ids = [
            <soft_clipper::LemonSoftClipper as ClapPlugin>::CLAP_ID,
            <fast_distortion::LemonFastDistortion as ClapPlugin>::CLAP_ID,
            <balance::LemonBalance as ClapPlugin>::CLAP_ID,
            <stereo_enhancer::LemonStereoEnhancer as ClapPlugin>::CLAP_ID,
            <transient_processor::LemonTransientProcessor as ClapPlugin>::CLAP_ID,
            <chorus::LemonChorus as ClapPlugin>::CLAP_ID,
            <stereo_shaper::LemonStereoShaper as ClapPlugin>::CLAP_ID,
            <filter::LemonFilter as ClapPlugin>::CLAP_ID,
            <flanger::LemonFlanger as ClapPlugin>::CLAP_ID,
            <phaser::LemonPhaser as ClapPlugin>::CLAP_ID,
        ];
        let classes = [
            <soft_clipper::LemonSoftClipper as Vst3Plugin>::VST3_CLASS_ID,
            <fast_distortion::LemonFastDistortion as Vst3Plugin>::VST3_CLASS_ID,
            <balance::LemonBalance as Vst3Plugin>::VST3_CLASS_ID,
            <stereo_enhancer::LemonStereoEnhancer as Vst3Plugin>::VST3_CLASS_ID,
            <transient_processor::LemonTransientProcessor as Vst3Plugin>::VST3_CLASS_ID,
            <chorus::LemonChorus as Vst3Plugin>::VST3_CLASS_ID,
            <stereo_shaper::LemonStereoShaper as Vst3Plugin>::VST3_CLASS_ID,
            <filter::LemonFilter as Vst3Plugin>::VST3_CLASS_ID,
            <flanger::LemonFlanger as Vst3Plugin>::VST3_CLASS_ID,
            <phaser::LemonPhaser as Vst3Plugin>::VST3_CLASS_ID,
        ];
        for i in 0..ids.len() {
            for j in i + 1..ids.len() {
                assert_ne!(ids[i], ids[j]);
                assert_ne!(classes[i], classes[j]);
            }
        }
        assert_eq!(<balance::LemonBalance as Plugin>::NAME, "Lemon Balance");
    }

    /// The older pages' cards (their ranges end before the last number): 6 px apart, 8 px from the editor's sides and
    /// over the hint well; the displays as far inside their cards on every side.
    #[test]
    fn the_older_pages_cards_are_6_px_apart_and_8_from_the_edges() {
        let older = [soft_clipper::SPEC, fast_distortion::SPEC, balance::SPEC, stereo_enhancer::SPEC, transient_processor::SPEC, chorus::SPEC, stereo_shaper::SPEC];
        for s in older {
            let mut cards: Vec<Rect> = s.cards.iter().map(|k| Rect::span(k.x0, k.x1, k.y0, k.y1)).collect();
            cards.extend(s.controls.iter().filter_map(|c| match *c {
                Control::Tile { x0, y0, x1, y1, .. } => Some(Rect::span(x0, x1, y0, y1)),
                _ => None,
            }));
            let w = s.size.0 as f32;
            assert_eq!(cards.iter().map(|r| r.x).fold(w, f32::min), 8.0, "{}", s.name);
            assert_eq!(cards.iter().map(|r| r.right()).fold(0.0, f32::max), w - 8.0, "{}", s.name);
            // The next card in its row starts 6 px after each.
            for a in &cards {
                let next = cards.iter().filter(|b| b.y == a.y && b.x > a.x).map(|b| b.x).fold(w, f32::min);
                assert!(next == w || next == a.right() + 6.0, "{} {a:?}", s.name);
            }
            let foot = cards.iter().map(|r| r.bottom()).fold(0.0, f32::max);
            assert_eq!(s.hint.map_or(s.size.1 as f32, |h| h.y), foot + 8.0, "{}", s.name);
            if let Some(d) = &s.display {
                let k = cards.iter().find(|k| k.x <= d.r.x && d.r.right() <= k.right()).unwrap();
                assert_eq!([d.r.x - k.x, k.right() - d.r.right(), d.r.y - k.y, k.bottom() - d.r.bottom()], [8.0; 4], "{}", s.name);
            }
        }
    }

    #[test]
    fn editor_edits_reach_the_sound_and_stored_bytes_play_as_stored() {
        let mut p = soft_clipper::LemonSoftClipper::default();
        assert_eq!(&p.settings()[..2], &[100, 128]);
        let id = p.params.p[0].as_ptr();
        p.params.live.set(id, 0.5);
        assert_eq!(p.settings()[0], 64);
        // A stored threshold of 0 (below the knob's 1) plays as stored while the knob is not moved.
        let q = FxParams::new(soft_clipper::SPEC);
        q.set_raw(vec![0, 0, 0, 0, 128, 0, 0, 0]);
        let mut p = soft_clipper::LemonSoftClipper { params: Arc::new(q), ..Default::default() };
        // The parameter is at its start (100), the stored field (0) differs: the parameter wins (it was edited).
        assert_eq!(p.settings()[0], 100);
        let id = p.params.p[0].as_ptr();
        p.params.live.set(id, 0.0);
        assert_eq!(p.settings()[0], 0);
    }

    /// The factory presets (`crates/os-session/factory-presets/<name>/`, one level of category folders) list every
    /// parameter by its name, as its step count from the minimum, and hold FL's presets (spec
    /// plugins/factory-presets.md).
    #[test]
    fn factory_presets_list_every_parameter_and_hold_fls_states() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/os-session/factory-presets");
        // Every preset of a plugin, as `[category/]name`.
        let all = |spec: &Spec| -> Vec<String> {
            let mut names = Vec::new();
            for e in std::fs::read_dir(root.join(spec.name)).unwrap() {
                let e = e.unwrap();
                let name = e.file_name().into_string().unwrap();
                if e.file_type().unwrap().is_dir() {
                    for f in std::fs::read_dir(e.path()).unwrap() {
                        let f = f.unwrap().file_name().into_string().unwrap();
                        names.push(format!("{name}/{}", f.strip_suffix(".ospreset").unwrap()));
                    }
                } else {
                    names.push(name.strip_suffix(".ospreset").unwrap().to_string());
                }
            }
            names
        };
        let read = |spec: &Spec, preset: &str| -> Vec<i32> {
            let text = std::fs::read_to_string(root.join(spec.name).join(format!("{preset}.ospreset"))).unwrap();
            let mut lines = text.lines();
            assert_eq!(lines.next(), Some("OSPRESET 1"));
            let head = lines.next().unwrap();
            assert!(head.starts_with(&format!("plugin={}	", spec.name)), "{head}");
            let mut v: Vec<Option<i32>> = vec![None; spec.settings.len()];
            for l in lines.filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
                let (name, steps) = l.split_once(" = ").unwrap();
                let k = spec.settings.iter().position(|s| s.name == name).unwrap_or_else(|| panic!("{}: {name}", spec.name));
                let (min, max) = spec.settings[k].range;
                let steps: i32 = steps.parse().unwrap();
                assert!((0..=max - min).contains(&steps), "{} {preset}: {name} = {steps}", spec.name);
                v[k] = Some(min + steps);
            }
            v.into_iter().map(|x| x.expect("every parameter listed")).collect()
        };
        for spec in [soft_clipper::SPEC, fast_distortion::SPEC, stereo_enhancer::SPEC, transient_processor::SPEC, chorus::SPEC, stereo_shaper::SPEC, filter::SPEC] {
            for name in all(spec) {
                read(spec, &name);
            }
            // Lemon Chorus starts on the spec's defaults; FL's "Default" preset has LFO 1's wave at 0 (the same shape).
            let mut start = spec.start();
            if spec.name == chorus::SPEC.name {
                start[os_engine::effects::chorus::WAVE[0]] = 0;
            }
            assert_eq!(read(spec, "Default"), start, "{}", spec.name);
        }
        assert_eq!(read(fast_distortion::SPEC, "Compressor"), [192, 1, 0, 104, 93]);
        assert_eq!(read(fast_distortion::SPEC, "Warmth"), [82, 7, 0, 128, 128]);
        assert_eq!(read(stereo_enhancer::SPEC, "For strings"), [-18, 256, -54, -248, 1, 0]);
        assert_eq!(read(stereo_enhancer::SPEC, "Subtle"), [0, 256, -40, -24, 1, 0]);
        assert_eq!(read(transient_processor::SPEC, "Overdriven"), [120, 110, 160, 53, 2, 1, 50, 80, 1]);
        assert_eq!(read(transient_processor::SPEC, "Subtle attack"), [132, 0, 80, 80, 0, 1, 0, 80, 1]);
        assert_eq!(std::fs::read_dir(root.join(transient_processor::SPEC.name)).unwrap().count(), 10);
        assert_eq!(read(chorus::SPEC, "Detune"), [40, 4375, 149, 3229, 0, 781, 587, 0, 1024, 65, 4531, 491]);
        assert_eq!(read(chorus::SPEC, "Ensemble"), [115, 3669, 0, 1458, 0, 0, 0, 0, 0, 0, 1719, 0]);
        assert_eq!(all(chorus::SPEC).len(), 8);
        // The Stereo Shaper's presets without the difference output (it has no parameter): FL's 21 of 25.
        assert_eq!(read(stereo_shaper::SPEC, "Mixing/LR to MS"), [8076, 8076, -8076, 8076, 0, 0, 1]);
        assert_eq!(read(stereo_shaper::SPEC, "Effects/Stereoize 3"), [0, 12800, 12800, 0, 1408, -2496, 1]);
        assert_eq!(read(stereo_shaper::SPEC, "Effects/Narrow"), [8176, 12800, 12800, 8076, -1952, 0, 0]);
        assert_eq!(all(stereo_shaper::SPEC).len(), 21);
        // FL's four, Center on in each.
        assert_eq!(read(filter::SPEC, "Party next door"), [160, 1024, 864, 0, 0, 0, 1]);
        assert_eq!(read(filter::SPEC, "Tiny speakers"), [544, 0, 0, 1024, 464, 1, 1]);
        assert_eq!(all(filter::SPEC).len(), 4);
        // FL's 27 Flanger and 27 Phaser presets. Their Default presets are not what a new instance holds: the Flanger's has
        // the phase at 119 and the feedback at 24 (a new one 118 and 23), the Phaser's is a slower, all-wet sweep.
        for spec in [flanger::SPEC, phaser::SPEC] {
            for name in all(spec) {
                read(spec, &name);
            }
            assert_eq!(all(spec).len(), 27, "{}", spec.name);
        }
        let mut start = flanger::SPEC.start();
        (start[os_engine::effects::flanger::PHASE], start[os_engine::effects::flanger::FEED]) = (119, 24);
        assert_eq!(read(flanger::SPEC, "Default"), start);
        assert_eq!(read(flanger::SPEC, "Rotary"), [597, 938, 4740, 165, 4010, 501, 82, 629, 747, 4323, 3281, 4323]);
        assert_eq!(read(phaser::SPEC, "Default"), [1500, 0, 900, 0, 512, 11, 693, 0, 2500]);
        assert_eq!(read(phaser::SPEC, "Whale song"), [547, 953, 1000, 1024, 512, 22, 990, 0, 3047]);
    }
}
