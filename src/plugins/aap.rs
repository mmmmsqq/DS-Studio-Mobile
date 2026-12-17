//! AAP (Audio Plugins For Android): plugins that live in other apps on the device.
//!
//! An AAP plugin is an Android app with an `AudioPluginService`: the host binds it over Binder and audio/MIDI go
//! through shared memory (the plugin runs in its own process). aap-core's prebuilt `libandroidaudioplugin.so`
//! implements that side; the C++ bridge in `android/aap/aap_bridge.cpp` (`libaapbridge.so`) wraps its host API in a
//! small C ABI which this module loads with libloading (like the Gridline editor bridge). The Java side — aap-core's
//! Kotlin classes (the service connector, the metadata parsing) and `HoneydewAap.init`, which loads aap-core's native
//! library and hands it the app context — lives in the app's dex (`android/aap/`).
//!
//! Everything degrades gracefully: no bridge, no Android or no installed AAP plugin → an empty list and the app works
//! as before.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use os_host::{
    Descriptor, Format, HostedEffect, Instrument, Kind, Library, ParamEvent, ParamInfo, Plugin,
    SharedPlugin,
};

/// The largest block the bridge prepares the plugin for; `process` splits larger engine blocks.
const MAX_FRAMES: i32 = 2048;

/// Whether the in-process (local) loading fallback is tried when the RemotePluginService bind (and the wake-up
/// retry) fails. The remote path is the normal one; this is for devices where the bind can never be allowed.
const LOCAL_FALLBACK: bool = true;

/// One parameter of an AAP plugin (from its metadata: id/name/range/default in plain values).
#[derive(Clone, Debug)]
pub struct AapParam {
    pub index: i32,
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
}

/// An installed AAP plugin.
#[derive(Clone, Debug)]
pub struct AapInfo {
    pub id: String,
    pub name: String,
    pub developer: String,
    pub package: String,
    pub version: String,
    pub category: String,
    pub instrument: bool,
    pub params: Vec<AapParam>,
}

impl AapInfo {
    /// The plugin's uid in the app's plugin identity notation (`aap:<AAP unique id>`).
    pub fn uid(&self) -> String {
        format!("aap:{}", self.id)
    }

    pub fn descriptor(&self) -> Descriptor {
        Descriptor {
            format: Format::Aap,
            id: self.id.clone(),
            name: self.name.clone(),
            vendor: if self.developer.is_empty() {
                self.package.clone()
            } else {
                self.developer.clone()
            },
            version: self.version.clone(),
            features: Vec::new(),
            kind: if self.instrument {
                Kind::Instrument
            } else {
                Kind::Effect
            },
            path: PathBuf::from(&self.package),
        }
    }
}

// ------------------------------------------------------------------------------------------------ the C bridge

struct Bridge {
    _lib: libloading::Library,
    list: unsafe extern "C" fn() -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    create: unsafe extern "C" fn(*const c_char, i32, *mut c_char, i32) -> *mut c_void,
    create_local: unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        *const c_char,
        *const c_char,
        i32,
        *mut c_char,
        i32,
    ) -> *mut c_void,
    params: unsafe extern "C" fn(*mut c_void) -> *mut c_char,
    prepare: unsafe extern "C" fn(*mut c_void, i32, i32, *mut c_char, i32) -> i32,
    activate: unsafe extern "C" fn(*mut c_void, *mut c_char, i32) -> i32,
    deactivate: unsafe extern "C" fn(*mut c_void),
    process: unsafe extern "C" fn(*mut c_void, i32) -> i32,
    channel_count: unsafe extern "C" fn(*mut c_void, i32, i32) -> i32,
    channels: unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut *mut f32,
    set_param: unsafe extern "C" fn(*mut c_void, i32, f64) -> i32,
    add_ump: unsafe extern "C" fn(*mut c_void, *const u32, i32) -> i32,
    take_ump: unsafe extern "C" fn(*mut c_void, *mut u32, i32) -> i32,
    destroy: unsafe extern "C" fn(*mut c_void),
    install_handlers: unsafe extern "C" fn(),
}

fn load_bridge() -> Result<Arc<Bridge>, String> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "android")]
    if let Some(dir) = crate::android::native_lib_dir() {
        candidates.push(PathBuf::from(dir).join("libaapbridge.so"));
    }
    candidates.push(PathBuf::from("libaapbridge.so"));
    candidates.push(PathBuf::from("/tmp/aap/libaapbridge.so"));
    let mut errors: Vec<String> = Vec::new();
    for path in candidates {
        let lib = match unsafe { libloading::Library::new(&path) } {
            Ok(l) => l,
            Err(e) => {
                errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                match unsafe { lib.get($name) } {
                    Ok(s) => *s,
                    Err(e) => {
                        errors.push(format!("{}: {}: {e}", path.display(), String::from_utf8_lossy($name)));
                        continue;
                    }
                }
            }};
        }
        let built = Bridge {
            list: sym!(b"aap_bridge_list\0", unsafe extern "C" fn() -> *mut c_char),
            free: sym!(b"aap_bridge_free\0", unsafe extern "C" fn(*mut c_void)),
            create: sym!(
                b"aap_bridge_create\0",
                unsafe extern "C" fn(*const c_char, i32, *mut c_char, i32) -> *mut c_void
            ),
            create_local: sym!(
                b"aap_bridge_create_local\0",
                unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    *const c_char,
                    *const c_char,
                    i32,
                    *mut c_char,
                    i32
                ) -> *mut c_void
            ),
            params: sym!(
                b"aap_bridge_params\0",
                unsafe extern "C" fn(*mut c_void) -> *mut c_char
            ),
            prepare: sym!(
                b"aap_bridge_prepare\0",
                unsafe extern "C" fn(*mut c_void, i32, i32, *mut c_char, i32) -> i32
            ),
            activate: sym!(
                b"aap_bridge_activate\0",
                unsafe extern "C" fn(*mut c_void, *mut c_char, i32) -> i32
            ),
            deactivate: sym!(
                b"aap_bridge_deactivate\0",
                unsafe extern "C" fn(*mut c_void)
            ),
            process: sym!(
                b"aap_bridge_process\0",
                unsafe extern "C" fn(*mut c_void, i32) -> i32
            ),
            channel_count: sym!(
                b"aap_bridge_audio_channel_count\0",
                unsafe extern "C" fn(*mut c_void, i32, i32) -> i32
            ),
            channels: sym!(
                b"aap_bridge_audio_channels\0",
                unsafe extern "C" fn(*mut c_void, i32, i32) -> *mut *mut f32
            ),
            set_param: sym!(
                b"aap_bridge_set_param\0",
                unsafe extern "C" fn(*mut c_void, i32, f64) -> i32
            ),
            add_ump: sym!(
                b"aap_bridge_add_ump\0",
                unsafe extern "C" fn(*mut c_void, *const u32, i32) -> i32
            ),
            take_ump: sym!(
                b"aap_bridge_take_ump\0",
                unsafe extern "C" fn(*mut c_void, *mut u32, i32) -> i32
            ),
            destroy: sym!(b"aap_bridge_destroy\0", unsafe extern "C" fn(*mut c_void)),
            install_handlers: sym!(b"aap_bridge_install_handlers\0", unsafe extern "C" fn()),
            _lib: lib,
        };
        return Ok(Arc::new(built));
    }
    Err(errors.join("; "))
}

fn bridge_result() -> &'static Result<Arc<Bridge>, String> {
    static CACHE: OnceLock<Result<Arc<Bridge>, String>> = OnceLock::new();
    CACHE.get_or_init(load_bridge)
}

fn bridge() -> Option<Arc<Bridge>> {
    bridge_result().as_ref().ok().cloned()
}

// ------------------------------------------------------------------------------------------------ the plugin list

fn list() -> &'static Mutex<Vec<AapInfo>> {
    static LIST: OnceLock<Mutex<Vec<AapInfo>>> = OnceLock::new();
    LIST.get_or_init(|| Mutex::new(Vec::new()))
}

fn params_from_json(v: &serde_json::Value) -> Vec<AapParam> {
    let mut out = Vec::new();
    let Some(arr) = v.as_array() else {
        return out;
    };
    for (i, p) in arr.iter().enumerate() {
        out.push(AapParam {
            index: p.get("index").and_then(|x| x.as_i64()).unwrap_or(i as i64) as i32,
            id: p.get("id").and_then(|x| x.as_i64()).unwrap_or(i as i64) as u32,
            name: p.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
            min: p.get("min").and_then(|x| x.as_f64()).unwrap_or(0.0),
            max: p.get("max").and_then(|x| x.as_f64()).unwrap_or(1.0),
            default: p.get("default").and_then(|x| x.as_f64()).unwrap_or(0.0),
        });
    }
    out
}

fn take_json_string(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    let s = (unsafe { CStr::from_ptr(p) }).to_string_lossy().into_owned();
    if let Some(b) = bridge() {
        unsafe { (b.free)(p as *mut c_void) };
    }
    Some(s)
}

/// Queries the installed AAP plugins' metadata through the bridge; the raw JSON (or None).
fn query_raw() -> Option<String> {
    let b = bridge()?;
    take_json_string(unsafe { (b.list)() })
}

/// Queries the installed AAP plugins again (their services' metadata); returns how many there are.
pub fn refresh() -> usize {
    let raw = query_raw();
    let mut out: Vec<AapInfo> = Vec::new();
    if let Some(s) = raw
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(&s)
        && let Some(arr) = v.as_array()
    {
        for it in arr {
            let params = params_from_json(it.get("params").unwrap_or(&serde_json::Value::Null));
            out.push(AapInfo {
                id: it.get("id").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                name: it.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                developer: it.get("developer").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                package: it.get("package").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                version: it.get("version").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                category: it.get("category").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                instrument: it.get("instrument").and_then(|x| x.as_bool()).unwrap_or(false),
                params,
            });
        }
    }
    let n = out.len();
    if let Ok(mut g) = list().lock() {
        *g = out;
    }
    n
}

/// The AAP plugins installed now (the last [`refresh`]).
pub fn available() -> Vec<AapInfo> {
    list().lock().map(|g| g.clone()).unwrap_or_default()
}

/// The installed AAP plugin with uid `uid` (`aap:<id>`).
pub fn find(uid: &str) -> Option<AapInfo> {
    available().into_iter().find(|i| i.uid() == uid)
}

/// Called once at app start (Android): brings aap-core up, loads the bridge and lists the plugins.
pub fn startup() {
    #[cfg(target_os = "android")]
    {
        if let Some(b) = bridge() {
            unsafe { (b.install_handlers)() };
        }
        let _ = crate::android::aap_bootstrap();
        let _ = bridge_result();
        refresh();
    }
}

// ------------------------------------------------------------------------------------------------ the plugin

/// The AAP plugins' library: one plugin each (the service package is its path).
pub struct AapLibrary {
    descs: Vec<Descriptor>,
    info: AapInfo,
}

impl AapLibrary {
    pub fn new(info: AapInfo) -> Self {
        AapLibrary {
            descs: vec![info.descriptor()],
            info,
        }
    }
}

impl Library for AapLibrary {
    fn path(&self) -> &std::path::Path {
        &self.descs[0].path
    }

    fn plugins(&self) -> &[Descriptor] {
        &self.descs
    }

    fn create(self: Arc<Self>, _id: &str) -> Result<SharedPlugin, String> {
        let plugin = AapPlugin::create(self.info.clone())?;
        Ok(Arc::new(Mutex::new(plugin)) as SharedPlugin)
    }
}

/// One running AAP plugin instance (its audio lives in the plugin app's process).
struct AapPlugin {
    handle: *mut c_void,
    desc: Descriptor,
    params: Vec<AapParam>,
    /// The current parameter values, normalized 0..1 (in `params` order).
    norm: Vec<f64>,
    /// UMP words queued for the next `process` (notes, CCs, parameter changes).
    queue: Vec<u32>,
    rate: u32,
    prepared: i32,
    active: bool,
}

// SAFETY: the handle is owned by this instance; the bridge's functions are the only way it is used, and the plugin
// instance is behind the host's `Mutex` (the audio thread and the app thread never call it at once).
unsafe impl Send for AapPlugin {}

fn err_string(err: &[c_char]) -> String {
    let s = unsafe { CStr::from_ptr(err.as_ptr()) }.to_string_lossy().into_owned();
    if s.is_empty() {
        "unknown error".to_string()
    } else {
        s
    }
}

impl AapPlugin {
    fn create(info: AapInfo) -> Result<Self, String> {
        let b = bridge().ok_or_else(|| "AAP bridge not loaded".to_string())?;
        let cid = CString::new(info.id.clone()).map_err(|_| "bad plugin id".to_string())?;
        let mut err = [0 as c_char; 256];
        let mut handle = unsafe { (b.create)(cid.as_ptr(), 48000, err.as_mut_ptr(), err.len() as i32) };
        if handle.is_null() {
            let mut remote_err = err_string(&err);
            // Some devices (Xiaomi HyperOS) refuse to bind another app's service while that app's process is not
            // running (bindService returns false, no exception) but allow it once the plugin app is in the
            // background. Wake the plugin app up once and retry the bind.
            #[cfg(target_os = "android")]
            if !info.package.is_empty() {
                let _ = crate::android::aap_wake_plugin(&info.package);
                err = [0 as c_char; 256];
                handle = unsafe { (b.create)(cid.as_ptr(), 48000, err.as_mut_ptr(), err.len() as i32) };
                if handle.is_null() {
                    remote_err = err_string(&err);
                }
            }
            // Fallback: in-process (local) hosting, like FCL/ZL2 load a renderer APK's native library.
            let mut local_err = String::from("(local path only on Android)");
            #[cfg(target_os = "android")]
            if LOCAL_FALLBACK {
                match crate::android::aap_prepare_local(&info.id) {
                    Ok(text) if text.starts_with("OK") => {
                        let mut lib_dir = String::new();
                        let mut lib_path = String::new();
                        let mut entry = String::new();
                        let mut pkg = String::new();
                        for line in text.lines() {
                            if let Some(v) = line.strip_prefix("libDir=") {
                                lib_dir = v.to_string();
                            } else if let Some(v) = line.strip_prefix("libPath=") {
                                lib_path = v.to_string();
                            } else if let Some(v) = line.strip_prefix("entry=") {
                                entry = v.to_string();
                            } else if let Some(v) = line.strip_prefix("pkg=") {
                                pkg = v.to_string();
                            }
                        }
                        if lib_path.is_empty() {
                            local_err = "prepareLocal: no libPath".to_string();
                        } else {
                            // JUCE 运行时：System.load 触发 JNI_OnLoad，再用插件包的上下文调 initialiseJUCE
                            let juce = crate::android::aap_init_juce(&pkg, &lib_path);
                            let cl = CString::new(lib_dir).unwrap_or_default();
                            let cp = CString::new(lib_path.clone()).unwrap_or_default();
                            let ce = CString::new(entry).unwrap_or_default();
                            match juce {
                                Err(e) => local_err = format!("juce init failed: {}", e.replace('\n', "; ")),
                                Ok(()) => {
                                    let h2 = unsafe {
                                        (b.create_local)(
                                            cid.as_ptr(),
                                            cl.as_ptr(),
                                            cp.as_ptr(),
                                            ce.as_ptr(),
                                            48000,
                                            err.as_mut_ptr(),
                                            err.len() as i32,
                                        )
                                    };
                                    if h2.is_null() {
                                        local_err = format!("local failed: {}", err_string(&err));
                                    } else {
                                        handle = h2;
                                    }
                                }
                            }
                        }
                    }
                    Ok(text) => local_err = format!("prepareLocal: {}", text.replace('\n', "; ")),
                    Err(e) => local_err = format!("prepareLocal jni: {e}"),
                }
            }
            if handle.is_null() {
                return Err(format!("{remote_err}; in-process: {local_err}"));
            }
        }
        // the instance's own parameter list (its metadata, as the aap-core host sees it)
        let params = take_json_string(unsafe { (b.params)(handle) })
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .map(|v| params_from_json(&v))
            .unwrap_or_default();
        let mut norm = Vec::with_capacity(params.len());
        for p in &params {
            let d = if p.max > p.min {
                (p.default - p.min) / (p.max - p.min)
            } else {
                0.0
            };
            norm.push(d.clamp(0.0, 1.0));
        }
        let desc = info.descriptor();
        Ok(AapPlugin {
            handle,
            desc,
            params,
            norm,
            queue: Vec::new(),
            rate: 0,
            prepared: 0,
            active: false,
        })
    }

    /// Re-reads the instance's parameter metadata (parameters appear after prepare for in-process plugins).
    fn reload_params(&mut self) {
        let Some(b) = bridge() else { return };
        let Some(s) = take_json_string(unsafe { (b.params)(self.handle) }) else { return };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&s) else { return };
        let params = params_from_json(&v);
        if params.is_empty() {
            return;
        }
        let old_params = self.params.clone();
        let old_norm = self.norm.clone();
        let mut norm = Vec::with_capacity(params.len());
        for p in &params {
            let v = old_params
                .iter()
                .position(|o| o.id == p.id)
                .and_then(|j| old_norm.get(j).copied())
                .unwrap_or_else(|| {
                    let d = if p.max > p.min {
                        (p.default - p.min) / (p.max - p.min)
                    } else {
                        0.0
                    };
                    d.clamp(0.0, 1.0)
                });
            norm.push(v);
        }
        self.params = params;
        self.norm = norm;
    }

    fn set_index(&mut self, index: usize, value: f64) {
        if index >= self.params.len() {
            return;
        }
        let v = value.clamp(0.0, 1.0);
        if let Some(b) = bridge() {
            unsafe { (b.set_param)(self.handle, index as i32, v) };
        }
        self.norm[index] = v;
    }

    /// One process block (split to the prepared frame count): audio in/out through the AAP buffers.
    fn run(&mut self, left: &mut [f32], right: &mut [f32], input: bool) {
        let Some(b) = bridge() else {
            left.fill(0.0);
            right.fill(0.0);
            return;
        };
        let total = left.len();
        if !self.active || total == 0 {
            left.fill(0.0);
            right.fill(0.0);
            return;
        }
        let max = if self.prepared > 0 {
            self.prepared as usize
        } else {
            1
        };
        if !self.queue.is_empty() {
            unsafe { (b.add_ump)(self.handle, self.queue.as_ptr(), (self.queue.len() * 4) as i32) };
            self.queue.clear();
        }
        let in_ch = unsafe { (b.channel_count)(self.handle, 0, 0) }.max(0) as usize;
        let out_ch = unsafe { (b.channel_count)(self.handle, 1, 0) }.max(0) as usize;
        let mut off = 0usize;
        while off < total {
            let n = (total - off).min(max);
            if input {
                let chans = unsafe { (b.channels)(self.handle, 0, 0) };
                if !chans.is_null() {
                    unsafe {
                        if in_ch >= 1 {
                            let p = *chans;
                            if !p.is_null() {
                                std::ptr::copy_nonoverlapping(left.as_ptr().add(off), p, n);
                            }
                        }
                        if in_ch >= 2 {
                            let p = *chans.add(1);
                            if !p.is_null() {
                                std::ptr::copy_nonoverlapping(right.as_ptr().add(off), p, n);
                            }
                        }
                    }
                }
            }
            let got = unsafe { (b.process)(self.handle, n as i32) };
            if got <= 0 {
                left[off..off + n].fill(0.0);
                right[off..off + n].fill(0.0);
                off += n;
                continue;
            }
            let got = (got as usize).min(n);
            let chans = unsafe { (b.channels)(self.handle, 1, 0) };
            unsafe {
                let mut l = false;
                let mut r = false;
                if !chans.is_null() {
                    if out_ch >= 1 {
                        let p = *chans;
                        if !p.is_null() {
                            std::ptr::copy_nonoverlapping(p, left.as_mut_ptr().add(off), got);
                            l = true;
                        }
                    }
                    if out_ch >= 2 {
                        let p = *chans.add(1);
                        if !p.is_null() {
                            std::ptr::copy_nonoverlapping(p, right.as_mut_ptr().add(off), got);
                            r = true;
                        }
                    }
                }
                if !l {
                    left[off..off + got].fill(0.0);
                }
                if !r {
                    right[off..off + got].fill(0.0);
                }
            }
            off += got;
        }
        // drain the plugin's event output (parameter feedback is not shown yet)
        let mut tmp = [0u32; 64];
        unsafe { (b.take_ump)(self.handle, tmp.as_mut_ptr(), (tmp.len() * 4) as i32) };
    }
}

impl Drop for AapPlugin {
    fn drop(&mut self) {
        if let Some(b) = bridge()
            && !self.handle.is_null()
        {
            unsafe { (b.destroy)(self.handle) };
        }
        self.handle = std::ptr::null_mut();
    }
}

impl Plugin for AapPlugin {
    fn desc(&self) -> &Descriptor {
        &self.desc
    }

    fn activate(&mut self, rate: u32) -> bool {
        let Some(b) = bridge() else {
            return false;
        };
        if self.active && self.rate == rate {
            return true;
        }
        if self.active {
            unsafe { (b.deactivate)(self.handle) };
            self.active = false;
        }
        let mut err = [0 as c_char; 256];
        if self.prepared == 0 || self.rate != rate {
            if unsafe {
                (b.prepare)(
                    self.handle,
                    MAX_FRAMES,
                    rate as i32,
                    err.as_mut_ptr(),
                    err.len() as i32,
                )
            } != 0
            {
                return false;
            }
            self.prepared = MAX_FRAMES;
        }
        self.rate = rate;
        if unsafe { (b.activate)(self.handle, err.as_mut_ptr(), err.len() as i32) } != 0 {
            return false;
        }
        self.active = true;
        self.reload_params();
        true
    }

    fn idle(&mut self) {}

    fn has_editor(&self) -> bool {
        false
    }

    fn editor_open(&self) -> bool {
        false
    }

    fn open_editor(&mut self, _parent: *mut c_void, _scale: f32) -> Result<(u32, u32), String> {
        Err("AAP plugin editors are not hosted yet".to_string())
    }

    fn editor_size(&self) -> Option<(u32, u32)> {
        None
    }

    fn close_editor(&mut self) {}

    fn save_state(&self) -> Option<Vec<u8>> {
        None
    }

    fn load_state(&mut self, _data: &[u8]) -> bool {
        false
    }

    fn param_count(&self) -> usize {
        self.params.len()
    }

    fn param_info(&self, index: usize) -> Option<ParamInfo> {
        let p = self.params.get(index)?;
        let default = self.norm.get(index).copied().unwrap_or(0.0);
        Some(ParamInfo {
            id: p.id,
            name: p.name.clone(),
            unit: String::new(),
            group: String::new(),
            min: p.min,
            max: p.max,
            default,
            steps: 0,
            automatable: true,
            read_only: false,
            hidden: false,
            bypass: false,
            enumerated: false,
        })
    }

    fn param_value(&self, id: u32) -> Option<f64> {
        let i = self.params.iter().position(|p| p.id == id)?;
        self.norm.get(i).copied()
    }

    fn param_text(&self, id: u32, value: f64) -> Option<String> {
        let p = self.params.iter().find(|p| p.id == id)?;
        let plain = p.min + value.clamp(0.0, 1.0) * (p.max - p.min);
        Some(format!("{plain:.3}"))
    }

    fn set_param(&mut self, id: u32, value: f64) -> bool {
        let Some(i) = self.params.iter().position(|p| p.id == id) else {
            return false;
        };
        self.set_index(i, value);
        true
    }

    fn take_param_events(&mut self) -> Vec<ParamEvent> {
        Vec::new()
    }

    fn latency(&self) -> u32 {
        0
    }
}

impl Instrument for AapPlugin {
    fn note_on(&mut self, _offset: u32, key: u8, velocity: f32) {
        // MIDI 1.0 channel voice UMP: MT=2, group 0, status 0x90 (channel 1 note on)
        let vel = (velocity.clamp(0.0, 1.0) * 127.0).round() as u32;
        self.queue.push(0x2090_0000 | ((key as u32) << 8) | (vel & 0x7f));
    }

    fn note_off(&mut self, _offset: u32, key: u8) {
        self.queue.push(0x2080_0000 | ((key as u32) << 8) | 0x40);
    }

    fn process(&mut self, _rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(left, right, false);
    }

    fn param(&mut self, _offset: u32, index: u32, value: f64) {
        self.set_index(index as usize, value);
    }

    fn reset(&mut self) {
        self.queue.clear();
        // all notes off (CC 123) on channel 1
        self.queue.push(0x20b0_0000 | (123 << 8));
    }

    fn midi(&mut self, _offset: u32, message: [u8; 3]) {
        let w = 0x2000_0000
            | ((message[0] as u32) << 16)
            | ((message[1] as u32) << 8)
            | message[2] as u32;
        self.queue.push(w);
    }
}

impl HostedEffect for AapPlugin {
    fn process_fx(&mut self, _rate: u32, left: &mut [f32], right: &mut [f32]) {
        self.run(left, right, true);
    }

    fn param_fx(&mut self, _offset: u32, index: u32, value: f64) {
        self.set_index(index as usize, value);
    }
}
