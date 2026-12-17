//! Gridline's own editor pages, rendered offscreen: the `ds_gridline.clap` exports a small C API
//! (`ds_ui_*`) that draws Gridline's Dear ImGui editor for one plugin type into an RGBA image on its
//! own worker thread (its own EGL/GLES3 context), and takes pointer/wheel input back. This module
//! loads that API from the plugin file and wraps one editor per module.
//!
//! Only the Gridline CLAP file (`ds_gridline.clap`) has these entry points; every other plugin has
//! `is_gridline() == false` and keeps the generic parameter card.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Arc, Mutex, OnceLock};

use crate::song::plugin::PluginRef;

type CreateFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
type DestroyFn = unsafe extern "C" fn(*mut c_void);
type SetParamsFn = unsafe extern "C" fn(*mut c_void, *const f32, i32);
type RenderFn = unsafe extern "C" fn(*mut c_void, i32, i32, *mut u8) -> i32;
type SizeFn = unsafe extern "C" fn(*mut c_void, *mut i32, *mut i32) -> i32;
type GetParamsFn = unsafe extern "C" fn(*mut c_void, *mut f32, i32) -> i32;
type PointerFn = unsafe extern "C" fn(*mut c_void, i32, f32, f32);
type WheelFn = unsafe extern "C" fn(*mut c_void, f32);
type TakeAutomateFn = unsafe extern "C" fn(*mut c_void, *mut i32, i32) -> i32;
type WantsTextFn = unsafe extern "C" fn(*mut c_void) -> i32;
type GetTextFn = unsafe extern "C" fn(*mut c_void, *mut c_char, i32) -> i32;
type SetTextFn = unsafe extern "C" fn(*mut c_void, *const c_char);

/// The `ds_ui_*` C API of one loaded plugin file.
struct Api {
    _lib: libloading::Library,
    create: CreateFn,
    destroy: DestroyFn,
    set_params: SetParamsFn,
    render: RenderFn,
    size: SizeFn,
    get_params: GetParamsFn,
    pointer: PointerFn,
    wheel: WheelFn,
    take_automate: Option<TakeAutomateFn>,
    /// The editor's ImGui text fields (the offscreen editor has no keyboard of its own).
    wants_text: Option<WantsTextFn>,
    get_text: Option<GetTextFn>,
    set_text: Option<SetTextFn>,
}

// SAFETY: the function pointers call into the plugin's C ABI; libloading's Library keeps it loaded.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn api_for(path: &str) -> Option<Arc<Api>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Api>>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(path).cloned()) {
        return hit;
    }
    let loaded = load_api(path);
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_string(), loaded.clone());
    }
    loaded
}

fn load_api(path: &str) -> Option<Arc<Api>> {
    // The CLAP plugin file is already loaded by the host (it is how `ds_gridline.clap` is read); a
    // second dlopen only adds a reference to the same image and lets us find the `ds_ui_*` symbols.
    let lib = unsafe { libloading::Library::new(path) }.ok()?;
    unsafe {
        let sym = |name: &[u8]| -> Option<*const c_void> {
            let s: libloading::Symbol<'_, *const c_void> = lib.get(name).ok()?;
            Some(*s)
        };
        let create = sym(b"ds_ui_create\0")?;
        let destroy = sym(b"ds_ui_destroy\0")?;
        let set_params = sym(b"ds_ui_set_params\0")?;
        let render = sym(b"ds_ui_render\0")?;
        let size = sym(b"ds_ui_size\0")?;
        let get_params = sym(b"ds_ui_get_params\0")?;
        let pointer = sym(b"ds_ui_pointer\0")?;
        let wheel = sym(b"ds_ui_wheel\0")?;
        // Newer files: the knob menu's `Create automation clip` for the host app.
        let take_automate = sym(b"ds_ui_take_automate\0");
        let wants_text = sym(b"ds_ui_wants_text\0");
        let get_text = sym(b"ds_ui_get_text\0");
        let set_text = sym(b"ds_ui_set_text\0");
        Some(Arc::new(Api {
            _lib: lib,
            create: std::mem::transmute::<*const c_void, CreateFn>(create),
            destroy: std::mem::transmute::<*const c_void, DestroyFn>(destroy),
            set_params: std::mem::transmute::<*const c_void, SetParamsFn>(set_params),
            render: std::mem::transmute::<*const c_void, RenderFn>(render),
            size: std::mem::transmute::<*const c_void, SizeFn>(size),
            get_params: std::mem::transmute::<*const c_void, GetParamsFn>(get_params),
            pointer: std::mem::transmute::<*const c_void, PointerFn>(pointer),
            wheel: std::mem::transmute::<*const c_void, WheelFn>(wheel),
            take_automate: take_automate.map(|p| std::mem::transmute::<*const c_void, TakeAutomateFn>(p)),
            wants_text: wants_text.map(|p| std::mem::transmute::<*const c_void, WantsTextFn>(p)),
            get_text: get_text.map(|p| std::mem::transmute::<*const c_void, GetTextFn>(p)),
            set_text: set_text.map(|p| std::mem::transmute::<*const c_void, SetTextFn>(p)),
        }))
    }
}

/// Whether a module's plugin is a Gridline plugin (its CLAP id starts `org.openstudio.ds-` and the
/// file is `ds_gridline.clap`), so it has the original Gridline editor.
pub fn is_gridline(plugin: &PluginRef) -> bool {
    plugin.format.eq_ignore_ascii_case("clap")
        && plugin.id.starts_with("org.openstudio.ds-")
        && plugin
            .path
            .to_ascii_lowercase()
            .ends_with("ds_gridline.clap")
}

/// One Gridline editor (a worker thread inside the plugin file draws it).
pub struct Editor {
    api: Arc<Api>,
    handle: *mut c_void,
    /// The editor's content size in its own logical pixels, measured by the first frame.
    pub content: (u32, u32),
    failed: bool,
    scratch: Vec<u8>,
}

impl Editor {
    /// Creates an editor for the plugin with file `path` and CLAP id `id`.
    pub fn create(path: &str, id: &str) -> Option<Editor> {
        let api = api_for(path)?;
        // `org.openstudio.ds-minitrim` → Gridline type `gl.minitrim`.
        let short = id.strip_prefix("org.openstudio.ds-")?;
        let ty = CString::new(format!("gl.{short}")).ok()?;
        let handle = unsafe { (api.create)(ty.as_ptr()) };
        if handle.is_null() {
            return None;
        }
        Some(Editor {
            api,
            handle,
            content: (0, 0),
            failed: false,
            scratch: Vec::new(),
        })
    }

    /// The normalized host parameters (module params `1..`).
    pub fn set_params(&self, normalized: &[f32]) {
        if normalized.is_empty() {
            return;
        }
        unsafe { (self.api.set_params)(self.handle, normalized.as_ptr(), normalized.len() as i32) };
    }

    /// Draws one frame at `w`×`h` pixels; `rgba` receives the pixels (top-left origin, RGBA8).
    pub fn render(&mut self, w: u32, h: u32) -> Option<&[u8]> {
        if self.failed || w == 0 || h == 0 {
            return None;
        }
        self.scratch.resize(w as usize * h as usize * 4, 0);
        let ok = unsafe {
            (self.api.render)(
                self.handle,
                w as i32,
                h as i32,
                self.scratch.as_mut_ptr(),
            )
        };
        if ok == 0 {
            self.failed = true;
            return None;
        }
        let (mut cw, mut ch) = (0i32, 0i32);
        unsafe { (self.api.size)(self.handle, &mut cw, &mut ch) };
        if cw > 0 && ch > 0 {
            self.content = (cw as u32, ch as u32);
        }
        Some(&self.scratch)
    }

    /// The plugin parameters as the editor has them now (normalized), after a frame.
    pub fn params(&self, out: &mut [f32]) -> usize {
        if out.is_empty() {
            return 0;
        }
        unsafe { (self.api.get_params)(self.handle, out.as_mut_ptr(), out.len() as i32) as usize }
    }

    /// 0 move, 1 down, 2 up, 3 leave; `x`/`y` in the editor's logical pixels.
    pub fn pointer(&self, kind: i32, x: f32, y: f32) {
        unsafe { (self.api.pointer)(self.handle, kind, x, y) };
    }

    /// A wheel notch (`dy` lines).
    pub fn wheel(&self, dy: f32) {
        unsafe { (self.api.wheel)(self.handle, dy) };
    }

    /// The plugin parameter indexes whose knob menu picked `Create automation clip` since the last call.
    pub fn take_automate(&self) -> Vec<i32> {
        let Some(f) = self.api.take_automate else {
            return Vec::new();
        };
        let mut out = [0i32; 16];
        let n = unsafe { f(self.handle, out.as_mut_ptr(), out.len() as i32) };
        let n = (n.max(0) as usize).min(out.len());
        out[..n].to_vec()
    }

    /// An ImGui text field of the editor is being edited (the offscreen editor has no keyboard of its own).
    pub fn wants_text(&self) -> bool {
        self.api.wants_text.is_some_and(|f| unsafe { f(self.handle) } != 0)
    }

    /// The active text field's text, after a frame.
    pub fn text(&self) -> String {
        let Some(f) = self.api.get_text else {
            return String::new();
        };
        let mut buf = vec![0u8; 1024];
        let n = unsafe { f(self.handle, buf.as_mut_ptr() as *mut c_char, buf.len() as i32) };
        let n = (n.max(0) as usize).min(buf.len() - 1);
        buf.truncate(n);
        String::from_utf8_lossy(&buf).into_owned()
    }

    /// Puts `text` into the active text field (the app's native text dialog's result).
    pub fn set_text(&self, text: &str) {
        if let Some(f) = self.api.set_text
            && let Ok(c) = CString::new(text)
        {
            unsafe { f(self.handle, c.as_ptr()) };
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { (self.api.destroy)(self.handle) };
            self.handle = std::ptr::null_mut();
        }
    }
}

// `Editor` is only used on the UI thread; the worker thread inside the plugin owns its own state.
unsafe impl Send for Editor {}

/// The automation tracks the app should add for Gridline plugin params: (channel id, module instance id, module param
/// index ≥ 1), queued by an editor whose knob menu picked `Create automation clip`, drained by the app each frame.
static AUTOMATE: OnceLock<Mutex<Vec<(i32, i32, i32)>>> = OnceLock::new();

/// Ask the app for an automation track on module param `param` (≥ 1) of the Gridline plugin module.
pub fn request_automate(channel_id: i32, instance_id: i32, param: i32) {
    if let Ok(mut q) = AUTOMATE.get_or_init(|| Mutex::new(Vec::new())).lock() {
        q.push((channel_id, instance_id, param));
    }
}

/// The automation tracks asked for since the last call.
pub fn take_automate() -> Vec<(i32, i32, i32)> {
    AUTOMATE
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|mut q| std::mem::take(&mut *q))
        .unwrap_or_default()
}

/// The Gridline type of a CLAP id (`gl.minitrim`), for tests.
pub fn type_of(id: &str) -> Option<String> {
    id.strip_prefix("org.openstudio.ds-").map(|t| format!("gl.{t}"))
}

/// CLI probe: renders one plugin's editor to `<out>` (PPM) — used by tests on the device.
/// Arguments: `<clap path> <clap id> <w> <h> <out.ppm>`. Returns 0 on success.
pub fn probe(path: &str, id: &str, w: u32, h: u32, out: &str) -> i32 {
    let api = match api_for(path) {
        Some(a) => a,
        None => return 2,
    };
    let ty = match id.strip_prefix("org.openstudio.ds-") {
        Some(t) => format!("gl.{t}"),
        None => return 3,
    };
    let c = match CString::new(ty) {
        Ok(c) => c,
        Err(_) => return 4,
    };
    let handle = unsafe { (api.create)(c.as_ptr()) };
    if handle.is_null() {
        return 5;
    }
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let ok = unsafe { (api.render)(handle, w as i32, h as i32, buf.as_mut_ptr()) };
    if ok == 0 {
        unsafe { (api.destroy)(handle) };
        return 6;
    }
    let (mut cw, mut ch) = (0i32, 0i32);
    unsafe { (api.size)(handle, &mut cw, &mut ch) };
    let mut ppm = format!("P6\n{} {}\n255\n", w, h).into_bytes();
    for px in buf.chunks_exact(4) {
        ppm.extend_from_slice(&px[..3]);
    }
    let _ = std::fs::write(out, ppm);
    unsafe { (api.destroy)(handle) };
    0
}

/// A little of the CString/CStr helpers kept for the probe above.
#[allow(dead_code)]
fn cstr(p: *const c_char) -> String {
    unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
