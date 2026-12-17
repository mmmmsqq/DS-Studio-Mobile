//! Facet's editor: the landscape player page drawn into the host's card (`os_plugkit::gui`, which is Honeydew's
//! `embed` window on the phone), with its input handled here.

use std::any::Any;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use nih_plug::prelude::*;
use os_ui::Rect;

use crate::view::{self, Target, ViewState};
use crate::{FacetParams, Shared};

pub struct FacetEditor {
    params: Arc<FacetParams>,
    shared: Arc<Shared>,
    scale: AtomicU32,
    #[cfg(any(target_os = "linux", all(feature = "embed", not(target_os = "macos"))))]
    slot: os_plugkit::gui::Slot,
}

impl FacetEditor {
    pub fn new(params: Arc<FacetParams>, shared: Arc<Shared>) -> Self {
        Self {
            params,
            shared,
            scale: AtomicU32::new(1f32.to_bits()),
            #[cfg(any(target_os = "linux", all(feature = "embed", not(target_os = "macos"))))]
            slot: Default::default(),
        }
    }

    fn notify(&self) {
        #[cfg(any(target_os = "linux", all(feature = "embed", not(target_os = "macos"))))]
        os_plugkit::gui::notify(&self.slot);
    }
}

impl Editor for FacetEditor {
    fn spawn(&self, parent: ParentWindowHandle, context: Arc<dyn GuiContext>) -> Box<dyn Any + Send> {
        let scale = f32::from_bits(self.scale.load(Ordering::Relaxed));
        match parent {
            #[cfg(any(target_os = "linux", all(feature = "embed", not(target_os = "macos"))))]
            ParentWindowHandle::X11Window(window) => Box::new(gui::open(
                window,
                scale,
                self.params.clone(),
                self.shared.clone(),
                context,
                &self.slot,
            )),
            _ => {
                let _ = (context, scale);
                Box::new(())
            }
        }
    }

    fn size(&self) -> (u32, u32) {
        (view::W as u32, view::H as u32)
    }

    fn set_scale_factor(&self, factor: f32) -> bool {
        self.scale.store(factor.to_bits(), Ordering::Relaxed);
        true
    }

    fn param_value_changed(&self, _id: &str, _normalized_value: f32) {
        self.notify();
    }
    fn param_modulation_changed(&self, _id: &str, _modulation_offset: f32) {
        self.notify();
    }
    fn param_values_changed(&self) {
        self.notify();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Btn {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy)]
enum Act {
    Repaint,
    Lock,
}

#[derive(Clone, Copy)]
enum Drag {
    Knob { target: Target, start: f32, y: f32 },
    Slider { id: &'static str, r: Rect },
    Pickup,
    HandPos,
    Velocity,
}

/// The editor's interaction state (GUI thread only).
pub struct Logic {
    params: Arc<FacetParams>,
    ptrs: HashMap<String, ParamPtr>,
    shared: Arc<Shared>,
    ctx: Option<Arc<dyn GuiContext>>,
    st: ViewState,
    pub(crate) hits: Vec<(Target, Rect)>,
    drag: Option<Drag>,
    pressing: Option<(usize, i32)>,
    pressing_key: Option<u8>,
}

impl Logic {
    pub fn new(params: Arc<FacetParams>, shared: Arc<Shared>, ctx: Option<Arc<dyn GuiContext>>) -> Self {
        let ptrs = params.param_map().into_iter().map(|(id, p, _)| (id, p)).collect();
        Self {
            params,
            ptrs,
            shared,
            ctx,
            st: ViewState::default(),
            hits: Vec::new(),
            drag: None,
            pressing: None,
            pressing_key: None,
        }
    }

    fn plain_of(&self, id: &str) -> f32 {
        match self.ptrs.get(id) {
            Some(p) => unsafe { p.modulated_plain_value() },
            None => 0.0,
        }
    }

    fn norm_of(&self, id: &str) -> f32 {
        match self.ptrs.get(id) {
            Some(p) => unsafe { p.modulated_normalized_value() },
            None => 0.0,
        }
    }

    fn name_of(&self, id: &str) -> String {
        match self.ptrs.get(id) {
            Some(p) => unsafe { p.name().to_owned() },
            None => String::new(),
        }
    }

    fn text_of(&self, id: &str) -> String {
        match self.ptrs.get(id) {
            Some(p) => {
                let text = unsafe { p.normalized_value_to_string(p.modulated_normalized_value(), true) };
                // nih-plug's booleans read Off / On: the editor is Chinese.
                match text.as_str() {
                    "Off" => "关".to_owned(),
                    "On" => "开".to_owned(),
                    _ => text,
                }
            }
            None => String::new(),
        }
    }

    /// Writes a parameter's normalised value as the host expects (a gesture, one value, then its end).
    fn set_norm(&mut self, id: &str, norm: f32) {
        let Some(ctx) = &self.ctx else { return };
        let Some(p) = self.ptrs.get(id).copied() else { return };
        unsafe {
            ctx.raw_begin_set_parameter(p);
            ctx.raw_set_parameter_normalized(p, norm.clamp(0.0, 1.0));
            ctx.raw_end_set_parameter(p);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<(Target, Rect)> {
        self.hits.iter().rev().find(|(_, r)| r.contains(x, y)).map(|(t, r)| (*t, *r))
    }

    pub(crate) fn paint(&mut self, c: &mut os_ui::Canvas) -> Vec<(Target, Rect)> {
        view::paint(c, self, &self.st)
    }

    fn velocity(&self) -> f32 {
        self.plain_of("velocity").clamp(0.05, 1.0)
    }

    /// Plucks string `s` at fret `f` (the fingerboard's own press, sliding while the finger moves).
    fn pluck(&mut self, s: usize, f: i32) {
        self.pressing = Some((s, f));
        self.st.active = Some((s, f));
        self.shared.push_pluck(s as i32, f, self.velocity(), true);
    }

    /// The keyboard key `note` pressed or released: the key switch keys (HP / SL / SU / PM / TP / AU / S6…S1, the low
    /// keys) go as key switches (the engine's own), the others as notes of the C1 … C9 range.
    fn push_key(&mut self, note: u8, velocity: f32, down: bool) {
        let strum = self.plain_of("strum") > 0.5;
        if view::keyswitch_label(note, strum).is_some() {
            self.shared.push_keyswitch(note as i32, velocity, down);
        } else {
            self.shared.push_note(note as i32, velocity, down);
        }
    }

    fn press_key(&mut self, note: u8) {
        self.pressing_key = Some(note);
        self.push_key(note, self.velocity(), true);
    }

    fn set_param_toggle(&mut self, id: &str) {
        let on = self.plain_of(id) > 0.5;
        self.set_norm(id, if on { 0.0 } else { 1.0 });
    }

    fn down(&mut self, x: f32, y: f32, btn: Btn) -> Vec<Act> {
        if btn != Btn::Left {
            return Vec::new();
        }
        if view::on_fingerboard((x, y)) {
            if let Some((s, f)) = view::hit_fret(x, y) {
                self.pluck(s, f);
                return vec![Act::Repaint, Act::Lock];
            }
            return Vec::new();
        }
        let Some((t, r)) = self.hit(x, y) else { return Vec::new() };
        self.st.pressed = Some(t);
        match t {
            Target::Key(note) => self.press_key(note),
            Target::Pickup => {
                let t = 1.0 - ((x - r.x) / r.w).clamp(0.0, 1.0);
                let v = if t < 0.33 { 0.0 } else if t > 0.67 { 1.0 } else { 0.5 };
                self.set_norm("pickup", v);
                self.drag = Some(Drag::Pickup);
            }
            Target::Volume | Target::Tone => {
                let id = if t == Target::Volume { "volume" } else { "tone" };
                self.drag = Some(Drag::Knob { target: t, start: self.plain_of(id), y });
            }
            Target::Velocity => {
                let v = ((x - (r.x + 26.0)) / 62.0).clamp(0.0, 1.0);
                self.set_norm("velocity", v);
                self.drag = Some(Drag::Velocity);
            }
            Target::HandPos => {
                let p = view::hand_pos_at(x);
                self.set_norm("handPos", p as f32 / 20.0);
                self.drag = Some(Drag::HandPos);
            }
            Target::Capo => self.set_param_toggle("capoOn"),
            Target::Labels => self.st.show_names = !self.st.show_names,
            Target::Model => self.set_param_toggle("guitarModel"),
            Target::Panic => self.shared.panic_pressed(),
            Target::Tab(page) => self.st.page = page,
            Target::KeyShift(d) => {
                let (lo, hi) = shift_range(self.st.key_low, self.st.key_high, d);
                self.st.key_low = lo;
                self.st.key_high = hi;
            }
            Target::KeyFit => {
                self.st.key_low = 12;
                self.st.key_high = 100;
            }
            Target::Param(id) => {
                let v = ((x - r.x) / r.w).clamp(0.0, 1.0);
                self.set_norm(id, v);
                self.drag = Some(Drag::Slider { id, r });
            }
        }
        vec![Act::Repaint]
    }

    fn moved(&mut self, x: f32, y: f32) -> Vec<Act> {
        self.st.mouse = Some((x, y));
        // A finger dragging on the fingerboard slides: the old fret is released, the new one plucked.
        if let Some((s0, f0)) = self.pressing {
            if view::on_fingerboard((x, y)) {
                if let Some((s, f)) = view::hit_fret(x, y) {
                    if (s, f) != (s0, f0) {
                        self.shared.push_pluck(s0 as i32, f0, 0.0, false);
                        self.pluck(s, f);
                    }
                }
            }
            return vec![Act::Repaint];
        }
        // A finger dragging across the keyboard moves its note.
        if let Some(key0) = self.pressing_key {
            if let Some(n) = view::key_at(&self.st, x, y) {
                if n != key0 {
                    self.push_key(key0, 0.0, false);
                    self.press_key(n);
                }
            }
            return vec![Act::Repaint];
        }
        match self.drag {
            Some(Drag::Knob { target, start, y: y0 }) => {
                let id = match target {
                    Target::Volume => "volume",
                    Target::Tone => "tone",
                    _ => return vec![Act::Repaint],
                };
                let v = (start + (y0 - y) / 110.0).clamp(0.0, 1.0);
                self.set_norm(id, v);
            }
            Some(Drag::Slider { id, r }) => {
                let v = ((x - r.x) / r.w).clamp(0.0, 1.0);
                self.set_norm(id, v);
            }
            Some(Drag::Pickup) => {
                if let Some((_, r)) = self.hit(x, y) {
                    let t = 1.0 - ((x - r.x) / r.w).clamp(0.0, 1.0);
                    let v = if t < 0.33 { 0.0 } else if t > 0.67 { 1.0 } else { 0.5 };
                    self.set_norm("pickup", v);
                }
            }
            Some(Drag::HandPos) => {
                let p = view::hand_pos_at(x) as f32 / 20.0;
                self.set_norm("handPos", p);
            }
            Some(Drag::Velocity) => {
                if let Some((_, r)) = self.hit(x, y) {
                    let v = ((x - (r.x + 26.0)) / 62.0).clamp(0.0, 1.0);
                    self.set_norm("velocity", v);
                }
            }
            None => {}
        }
        vec![Act::Repaint]
    }

    fn up(&mut self, _btn: Btn) -> Vec<Act> {
        if let Some((s, f)) = self.pressing.take() {
            self.shared.push_pluck(s as i32, f, 0.0, false);
        }
        if let Some(n) = self.pressing_key.take() {
            self.push_key(n, 0.0, false);
        }
        self.drag = None;
        self.st.pressed = None;
        vec![Act::Repaint]
    }

    fn leave(&mut self) {
        self.st.mouse = None;
    }

    fn wheel(&mut self, x: f32, y: f32, notches: f32) -> Vec<Act> {
        if let Some((t, _)) = self.hit(x, y) {
            match t {
                Target::Volume | Target::Tone => {
                    let id = if t == Target::Volume { "volume" } else { "tone" };
                    let v = self.plain_of(id) + notches * 0.05;
                    self.set_norm(id, v);
                    return vec![Act::Repaint];
                }
                Target::Velocity => {
                    let v = self.plain_of("velocity") + notches * 0.05;
                    self.set_norm("velocity", v);
                    return vec![Act::Repaint];
                }
                _ => {}
            }
        }
        Vec::new()
    }

    /// A test's press and release (no window).
    #[cfg(test)]
    pub(crate) fn press(&mut self, x: f32, y: f32) {
        let _ = self.down(x, y, Btn::Left);
    }

    #[cfg(test)]
    pub(crate) fn release(&mut self) {
        let _ = self.up(Btn::Left);
    }

    #[cfg(test)]
    pub(crate) fn drag_to(&mut self, x: f32, y: f32) {
        let _ = self.moved(x, y);
    }
}

fn shift_range(low: u8, high: u8, by: i32) -> (u8, u8) {
    let span = i32::from(high) - i32::from(low);
    let lo = (i32::from(low) + by).clamp(0, 127 - span);
    (lo as u8, (lo + span) as u8)
}

impl view::Model for Logic {
    fn plain(&self, id: &str) -> f32 {
        self.plain_of(id)
    }
    fn norm(&self, id: &str) -> f32 {
        self.norm_of(id)
    }
    fn name(&self, id: &str) -> String {
        self.name_of(id)
    }
    fn text(&self, id: &str) -> String {
        self.text_of(id)
    }
}

#[cfg(any(target_os = "linux", all(feature = "embed", not(target_os = "macos"))))]
mod gui {
    use std::sync::Arc;

    use nih_plug::prelude::GuiContext;
    use os_plugkit::gui::{self as px, Button, Input, Window};
    use os_ui::Canvas;

    use super::{Act, Btn, Logic};
    use crate::view;
    use crate::{FacetParams, Shared};

    pub fn open(
        parent: px::Parent,
        scale: f32,
        params: Arc<FacetParams>,
        shared: Arc<Shared>,
        ctx: Arc<dyn GuiContext>,
        slot: &px::Slot,
    ) -> Option<px::EditorThread> {
        let scale = if scale > 0.0 { scale } else { 1.0 };
        let size = (
            (view::W * scale).round() as u32,
            (view::H * scale).round() as u32,
        );
        let logic = Logic::new(params, shared, Some(ctx));
        px::spawn(parent, size, slot, move |win| {
            let Ok(canvas) = Canvas::new(size.0, size.1, scale) else { return };
            let ed = Ed { win, canvas, buf: Vec::new(), scale, size, logic, dirty: true };
            ed.run();
        })
    }

    struct Ed {
        win: Window,
        canvas: Canvas,
        buf: Vec<u32>,
        scale: f32,
        size: (u32, u32),
        logic: Logic,
        dirty: bool,
    }

    fn btn(b: Button) -> Btn {
        match b {
            Button::Left => Btn::Left,
            Button::Right => Btn::Right,
            Button::Middle => Btn::Middle,
        }
    }

    impl Ed {
        fn run(mut self) {
            while let Some(input) = self.win.next() {
                match input {
                    Input::Expose => self.dirty = true,
                    Input::Tick => self.dirty = true,
                    Input::Down { x, y, btn: b, .. } => {
                        let (x, y) = (x / self.scale, y / self.scale);
                        let acts = self.logic.down(x, y, btn(b));
                        self.act(acts);
                    }
                    Input::Move { x, y } => {
                        let acts = self.logic.moved(x / self.scale, y / self.scale);
                        self.act(acts);
                    }
                    Input::Delta { dx, dy } => {
                        let (x, y) = self.logic.st.mouse.unwrap_or((0.0, 0.0));
                        let acts = self.logic.moved(x + dx / self.scale, y + dy / self.scale);
                        self.act(acts);
                    }
                    Input::Up { .. } => {
                        self.win.unlock();
                        let acts = self.logic.up(Btn::Left);
                        self.act(acts);
                    }
                    Input::Leave => {
                        if !self.win.locked() && self.logic.drag.is_none() {
                            self.logic.leave();
                            self.dirty = true;
                        }
                    }
                    Input::Wheel { x, y, notches } => {
                        let acts = self.logic.wheel(x / self.scale, y / self.scale, notches);
                        self.act(acts);
                    }
                    _ => {}
                }
                if self.dirty && self.win.idle() {
                    self.paint();
                }
            }
            os_plugkit::park!(self);
        }

        fn act(&mut self, acts: Vec<Act>) {
            for a in acts {
                match a {
                    Act::Repaint => self.dirty = true,
                    Act::Lock => self.win.lock(),
                }
            }
        }

        fn paint(&mut self) {
            self.dirty = false;
            let hits = self.logic.paint(&mut self.canvas);
            self.logic.hits = hits;
            self.buf.resize((self.size.0 * self.size.1) as usize, 0);
            self.canvas.copy_to_xrgb(&mut self.buf);
            self.win.blit(&self.buf, self.size.0, self.size.1);
        }
    }
}
