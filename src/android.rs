//! Android's NativeActivity entry point and access to app-private storage and APK assets.

use std::ffi::CString;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use android_activity::{AndroidApp, ndk::asset::Asset};

use crate::audio_engine::RecordTap;
use crate::recording::input::{InputRing, Mic};

static ACTIVITY: Mutex<Option<AndroidApp>> = Mutex::new(None);
static DISPLAY_DPI: AtomicU32 = AtomicU32::new(0);

/// The Activity refreshes physical density at creation and configuration changes; zero means unavailable.
pub fn display_dpi() -> f32 {
    f32::from_bits(DISPLAY_DPI.load(Ordering::Relaxed))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onDisplayDpi(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    dpi: jni::sys::jfloat,
) {
    DISPLAY_DPI.store(dpi.to_bits(), Ordering::Relaxed);
}

/// The window may cover the whole screen, the display cutout included (`HoneydewNotch.fillScreen`, on the UI thread): the
/// app then keeps its content off the notch itself, by [`safe_area_insets`]. Applied once for the value it has, so the
/// frame that asks costs an atomic read.
fn fill_screen() {
    if FILLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let applied = helper(|env, activity, class| {
        let method = env.get_static_method_id(class, "fillScreen", "(Ljava/lang/Object;)V")?;
        // SAFETY: `fillScreen` is that class's own `(Object)void`, and `args` holds one object.
        let args = [jni::sys::jvalue {
            l: activity.as_raw(),
        }];
        unsafe {
            env.call_static_method_unchecked(
                class,
                &method,
                jni::signature::ReturnType::Primitive(jni::signature::Primitive::Void),
                &args,
            )
        }
        .map(drop)
    });
    if let Err(err) = applied {
        eprintln!("full screen not asked: {err}");
        FILLED.store(false, Ordering::Release);
    }
}

/// [`fill_screen`] asked for.
static FILLED: AtomicBool = AtomicBool::new(false);

/// The display cutout's safe insets in points (`top, left, right, bottom`): the whole screen minus the notch, read once
/// the window has them and kept until [`forget_cutout`].
pub fn safe_area_insets(
    into_notch: bool,
    ppp: f32,
    viewport: [f32; 2],
) -> eframe::egui::SafeAreaInsets {
    use eframe::egui::epaint::MarginF32;
    let zero = MarginF32::ZERO;
    fill_screen();
    if into_notch {
        return eframe::egui::SafeAreaInsets(zero);
    }
    // The cutout's rectangles are in the window's physical pixels.
    let px = cutout_insets([viewport[0] * ppp, viewport[1] * ppp]);
    eframe::egui::SafeAreaInsets(MarginF32 {
        left: px[1] / ppp,
        right: px[2] / ppp,
        top: px[0] / ppp,
        bottom: px[3] / ppp,
    })
}

/// [`safe_area_insets`]'s reading, in physical pixels; all zero until the window has it.
fn cutout_insets(window: [f32; 2]) -> [f32; 4] {
    // A size that changed (a rotation) moves the notch to another edge: read again.
    let same = CUTOUT_SIZE.lock().is_ok_and(|size| *size == window);
    if let Ok(known) = CUTOUT.lock() {
        if same && (*known != [0.0; 4] || ASKED.load(Ordering::Acquire) >= ASK_LIMIT) {
            return *known;
        }
    }
    if let Ok(mut size) = CUTOUT_SIZE.lock() {
        *size = window;
    }
    // A window without its insets yet (the first frames) answers zeros: ask again, but not forever (a screen without a
    // cutout would never answer anything else).
    ASKED.fetch_add(1, Ordering::AcqRel);
    let read = helper(|env, activity, class| {
        let method = env.get_static_method_id(class, "cutoutInsets", "(Ljava/lang/Object;II)[I")?;
        let args = [
            jni::sys::jvalue {
                l: activity.as_raw(),
            },
            jni::sys::jvalue {
                i: window[0].round() as jni::sys::jint,
            },
            jni::sys::jvalue {
                i: window[1].round() as jni::sys::jint,
            },
        ];
        // SAFETY: `cutoutInsets` is that class's own `(Object)int[]`, and `args` holds one object.
        let result = unsafe {
            env.call_static_method_unchecked(
                class,
                &method,
                jni::signature::ReturnType::Array,
                &args,
            )
        }?;
        let array = jni::objects::JIntArray::from(result.l().expect("an int[]"));
        let mut values = [0i32; 4];
        env.get_int_array_region(&array, 0, &mut values)?;
        let px = values.map(|v| v as f32);
        if let Ok(mut cutout) = CUTOUT.lock() {
            *cutout = px;
        }
        Ok(())
    });
    if let Err(err) = read {
        eprintln!("cutout insets not read: {err}");
    }
    CUTOUT.lock().map(|c| *c).unwrap_or([0.0; 4])
}

/// Ask [`cutout_insets`] again (the setting changed, or the screen did).
pub fn forget_cutout() {
    if let Ok(mut cutout) = CUTOUT.lock() {
        *cutout = [0.0; 4];
    }
    if let Ok(mut size) = CUTOUT_SIZE.lock() {
        *size = [0.0; 2];
    }
    ASKED.store(0, Ordering::Release);
}

static CUTOUT: Mutex<[f32; 4]> = Mutex::new([0.0; 4]);
/// The window size [`CUTOUT`] was read for.
static CUTOUT_SIZE: Mutex<[f32; 2]> = Mutex::new([0.0; 2]);
/// Frames that asked for [`CUTOUT`], so a screen without a cutout stops costing a JNI call each frame.
static ASKED: AtomicU32 = AtomicU32::new(0);
const ASK_LIMIT: u32 = 90;

/// Runs `f` with the app's `HoneydewNotch` class: the Activity's own loader has it (this native thread's `find_class`
/// may not see the app's classes).
fn helper(
    f: impl FnOnce(
        &mut jni::JNIEnv<'_>,
        &jni::objects::JObject<'_>,
        &jni::objects::JClass<'_>,
    ) -> jni::errors::Result<()>,
) -> Result<(), String> {
    with_activity(|env, activity| {
        let activity_class = env.call_method(activity, "getClass", "()Ljava/lang/Class;", &[])?.l()?;
        let loader = env
            .call_method(&activity_class, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
            .l()?;
        let name = env.new_string("dev.daijro.honeydew.HoneydewNotch")?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&name).into()],
            )?
            .l()?;
        let class = jni::objects::JClass::from(class);
        f(env, activity, &class)
    })
}

/// Runs `f` with the app's `HoneydewAap` class (the AAP bootstrap): loaded through the Activity's class loader, as
/// [`helper`] does.
fn aap_helper(
    f: impl FnOnce(
        &mut jni::JNIEnv<'_>,
        &jni::objects::JObject<'_>,
        &jni::objects::JClass<'_>,
    ) -> jni::errors::Result<()>,
) -> Result<(), String> {
    with_activity(|env, activity| {
        let activity_class = env.call_method(activity, "getClass", "()Ljava/lang/Class;", &[])?.l()?;
        let loader = env
            .call_method(&activity_class, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
            .l()?;
        let name = env.new_string("dev.daijro.honeydew.HoneydewAap")?;
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[(&name).into()],
            )?
            .l()?;
        let class = jni::objects::JClass::from(class);
        f(env, activity, &class)
    })
}

/// Calls a static method of `HoneydewAap` with the Activity (a Context) that returns a String; null → None.
fn aap_static_string(name: &str, sig: &str) -> Result<Option<String>, String> {
    let mut out: Option<String> = None;
    let r = aap_helper(|env, activity, class| {
        let method = env.get_static_method_id(class, name, sig)?;
        // SAFETY: the class's own method with this signature; the argument is the Activity (a Context).
        let args = [jni::sys::jvalue { l: activity.as_raw() }];
        let res = unsafe {
            env.call_static_method_unchecked(
                class,
                &method,
                jni::signature::ReturnType::Object,
                &args,
            )
        }?;
        let obj = res.l()?;
        if !obj.is_null() {
            let s: String = env.get_string(&jni::objects::JString::from(obj))?.into();
            out = Some(s);
        }
        Ok(())
    });
    match r {
        Err(e) => Err(e),
        Ok(()) => Ok(out),
    }
}

/// Calls a static method of `HoneydewAap` with the Activity (a Context) and a String argument, returning a String
/// (null → None).
fn aap_static_string_arg(name: &str, sig: &str, arg: &str) -> Result<Option<String>, String> {
    let mut out: Option<String> = None;
    let r = aap_helper(|env, activity, class| {
        let method = env.get_static_method_id(class, name, sig)?;
        let jarg = env.new_string(arg)?;
        // SAFETY: the class's own method with this signature; the arguments are the Activity and a jstring.
        let args = [
            jni::sys::jvalue { l: activity.as_raw() },
            jni::sys::jvalue { l: jarg.as_raw() },
        ];
        let res = unsafe {
            env.call_static_method_unchecked(
                class,
                &method,
                jni::signature::ReturnType::Object,
                &args,
            )
        }?;
        let obj = res.l()?;
        if !obj.is_null() {
            let s: String = env.get_string(&jni::objects::JString::from(obj))?.into();
            out = Some(s);
        }
        Ok(())
    });
    match r {
        Err(e) => Err(e),
        Ok(()) => Ok(out),
    }
}

/// Calls a static method of `HoneydewAap` with the Activity (a Context) and two String arguments, returning a
/// String (null → None).
fn aap_static_string_arg2(name: &str, sig: &str, a: &str, b: &str) -> Result<Option<String>, String> {
    let mut out: Option<String> = None;
    let r = aap_helper(|env, activity, class| {
        let method = env.get_static_method_id(class, name, sig)?;
        let ja = env.new_string(a)?;
        let jb = env.new_string(b)?;
        // SAFETY: the class's own method with this signature; the arguments are the Activity and two jstrings.
        let args = [
            jni::sys::jvalue { l: activity.as_raw() },
            jni::sys::jvalue { l: ja.as_raw() },
            jni::sys::jvalue { l: jb.as_raw() },
        ];
        let res = unsafe {
            env.call_static_method_unchecked(
                class,
                &method,
                jni::signature::ReturnType::Object,
                &args,
            )
        }?;
        let obj = res.l()?;
        if !obj.is_null() {
            let s: String = env.get_string(&jni::objects::JString::from(obj))?.into();
            out = Some(s);
        }
        Ok(())
    });
    match r {
        Err(e) => Err(e),
        Ok(()) => Ok(out),
    }
}

/// Initializes the plugin's JUCE runtime in this process (see `HoneydewAap.initJuce`): System.load runs the
/// library's JNI_OnLoad and initialiseJUCE() sets up JUCE with the plugin package's context.
pub fn aap_init_juce(pkg: &str, lib_path: &str) -> Result<(), String> {
    match aap_static_string_arg2(
        "initJuce",
        "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        pkg,
        lib_path,
    )? {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Wakes the plugin app up (starts its launcher activity, waits, brings DS Studio back) so the system allows
/// binding its AudioPluginService (`HoneydewAap.wakePlugin`). The plugin app's process must be running for the
/// bind on devices that block it otherwise (Xiaomi HyperOS blocked it until the plugin app was running).
pub fn aap_wake_plugin(package: &str) -> Result<(), String> {
    match aap_static_string_arg(
        "wakePlugin",
        "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
        package,
    )? {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Prepares the in-process (local) hosting of an installed AAP plugin: its native library path, directory and
/// factory entry point (`HoneydewAap.prepareLocal`). The result's lines are `libDir=`, `libPath=` and `entry=`
/// (or `ERR ...`).
pub fn aap_prepare_local(plugin_id: &str) -> Result<String, String> {
    match aap_static_string_arg(
        "prepareLocal",
        "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
        plugin_id,
    )? {
        Some(text) => Ok(text),
        None => Err("prepareLocal returned null".to_string()),
    }
}

/// Brings up aap-core's Android side (`HoneydewAap.init`): loads libandroidaudioplugin and hands the app context to
/// it. The AAP plugins' services are bound by aap-core's own Java/Kotlin helpers, which live in the app's dex.
/// Returns the error message when it failed.
pub fn aap_bootstrap() -> Result<(), String> {
    match aap_static_string("init", "(Landroid/content/Context;)Ljava/lang/String;")? {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The directory the app's native libraries are loaded from (`ApplicationInfo.nativeLibraryDir`): the AAP bridge
/// library is loaded from here by its absolute path.
pub fn native_lib_dir() -> Option<String> {
    let mut out: Option<String> = None;
    let r = with_activity(|env, activity| {
        let info = env
            .call_method(activity, "getApplicationInfo", "()Landroid/content/pm/ApplicationInfo;", &[])?
            .l()?;
        let field = env.get_field(&info, "nativeLibraryDir", "Ljava/lang/String;")?;
        let dir = field.l()?;
        if !dir.is_null() {
            let s: String = env.get_string(&jni::objects::JString::from(dir))?.into();
            out = Some(s);
        }
        Ok(())
    });
    if r.is_ok() { out } else { None }
}

/// The microphone permission (`RECORD_AUDIO`): not asked (or the last answer was no, already told), asking, allowed,
/// denied.
static MIC: AtomicU8 = AtomicU8::new(UNASKED);
const UNASKED: u8 = 0;
const ASKING: u8 = 1;
const GRANTED: u8 = 2;
const DENIED: u8 = 3;

/// Whether the app may record. The first call asks (`HoneydewActivity.askMic`): allowed already, else the system's
/// question shows and its answer comes back (`onMic`). A denial is told once; the next call asks again (after two
/// denials Android answers at once, without the question).
pub fn mic() -> Mic {
    match MIC.load(Ordering::Acquire) {
        GRANTED => Mic::Granted,
        ASKING => Mic::Asking,
        DENIED => {
            let _ = MIC.compare_exchange(DENIED, UNASKED, Ordering::AcqRel, Ordering::Acquire);
            Mic::Denied
        }
        _ => {
            MIC.store(ASKING, Ordering::Release);
            let mut granted = false;
            let asked = with_activity(|env, activity| {
                granted = env.call_method(activity, "askMic", "()Z", &[])?.z()?;
                Ok(())
            });
            match asked {
                Ok(()) if granted => {
                    MIC.store(GRANTED, Ordering::Release);
                    Mic::Granted
                }
                Ok(()) => Mic::Asking,
                Err(err) => {
                    eprintln!("microphone permission not asked: {err}");
                    MIC.store(UNASKED, Ordering::Release);
                    Mic::Denied
                }
            }
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onMic(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    granted: jni::sys::jboolean,
) {
    MIC.store(
        if granted != 0 { GRANTED } else { DENIED },
        Ordering::Release,
    );
}

/// Headphones are among the outputs (wired, USB or Bluetooth), as the Activity's device callback last said.
static HEADPHONES: AtomicBool = AtomicBool::new(false);

/// Whether headphones play the sound, not the phone's speaker: monitoring may sound then
/// (`recording::input::may_monitor`).
pub fn headphones() -> bool {
    HEADPHONES.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onHeadphones(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    on: jni::sys::jboolean,
) {
    HEADPHONES.store(on != 0, Ordering::Release);
}

/// The inputs `Audio input:` lists (`HoneydewActivity.inputs`), as (device id, label): the phone's mics, a wired
/// headset's and USB audio. None when the Activity cannot say.
pub fn inputs() -> Vec<(i32, String)> {
    let mut list = String::new();
    let listed = with_activity(|env, activity| {
        let got = env.call_method(activity, "inputs", "()Ljava/lang/String;", &[])?;
        list = text(env, &got.l()?.into()).unwrap_or_default();
        Ok(())
    });
    if let Err(err) = listed {
        eprintln!("audio inputs not listed: {err}");
    }
    let parts: Vec<&str> = list.split_terminator('\0').collect();
    let pairs = parts.chunks_exact(2);
    pairs
        .filter_map(|p| Some((p[0].parse().ok()?, p[1].to_owned())))
        .collect()
}

/// Opens the input labelled `label` (one of [`inputs`]) at `rate` into a new ring: stereo float, else mono, at the
/// default input preset and in the performance mode of cpal's default input, the Sound mode's (Honeydew change, #130;
/// `honeydew_audio::device::low_latency`, 0.5.6). Through AAudio by its device id, as cpal opens a device by its name
/// only, which a headset's mic shares with its earphones. (ndk's `audio` feature is cpal's, for its AAudio host.)
pub fn open_input(
    label: &str,
    rate: u32,
) -> Result<(Arc<InputRing>, android_activity::ndk::audio::AudioStream), String> {
    use android_activity::ndk::audio::{
        AudioCallbackResult, AudioDirection, AudioFormat, AudioPerformanceMode, AudioStreamBuilder,
    };
    let (id, _) = (inputs().into_iter())
        .find(|(_, l)| l == label)
        .ok_or_else(|| format!("{label} is not connected."))?;
    let mut error = String::new();
    for channels in [2_usize, 1] {
        // Two seconds, as cpal's: the engine drains it once per render call.
        let ring = Arc::new(InputRing::new(channels, rate, 2 * rate as usize));
        let (fill, failed) = (ring.clone(), ring.clone());
        let builder = AudioStreamBuilder::new().map_err(|err| format!("{err:?}"))?;
        let opened = builder
            .direction(AudioDirection::Input)
            .device_id(id)
            .channel_count(channels as i32)
            .format(AudioFormat::PCM_Float)
            .sample_rate(rate as i32)
            .performance_mode(match honeydew_audio::device::low_latency() {
                true => AudioPerformanceMode::LowLatency,
                false => AudioPerformanceMode::None,
            })
            .data_callback(Box::new(move |_, data, frames| {
                let len = frames.max(0) as usize * channels;
                // SAFETY: AAudio hands `frames` frames of `channels` floats, the format asked for.
                let samples = unsafe { std::slice::from_raw_parts(data.cast::<f32>(), len) };
                fill.push(samples.iter().copied());
                AudioCallbackResult::Continue
            }))
            .error_callback(Box::new(move |_, _| failed.set_failed()))
            .open_stream();
        match opened {
            Ok(stream) => {
                stream.request_start().map_err(|err| format!("{err:?}"))?;
                return Ok((ring, stream));
            }
            Err(err) => error = format!("{err:?}"),
        }
    }
    Err(error)
}

/// The tap of the recording under way. No frame runs while the app is in the background, so an interruption ends the
/// take from Java's thread by disarming it (`onInterrupted`), and the app's next frame stops the transport
/// ([`interrupted`]).
static RECORDING: Mutex<Option<Arc<RecordTap>>> = Mutex::new(None);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

/// The recording under way, `tap` (each frame): while one runs, the app holds the audio focus
/// (`HoneydewActivity.recording`), and a call, another app taking the focus, or the app leaving the screen ends its
/// take there and then.
pub fn recording(tap: Option<&Arc<RecordTap>>) {
    let mut held = RECORDING.lock().expect("recording lock");
    if held.as_ref().map(Arc::as_ptr) == tap.map(Arc::as_ptr) {
        return;
    }
    *held = tap.cloned();
    drop(held);
    INTERRUPTED.store(false, Ordering::Release);
    let on = tap.is_some();
    let focus = with_activity(|env, activity| {
        env.call_method(activity, "recording", "(Z)V", &[on.into()])
            .map(drop)
    });
    if let Err(err) = focus {
        eprintln!("audio focus not changed: {err}");
    }
}

/// An interruption ended the recording's take since the last call.
pub fn interrupted() -> bool {
    INTERRUPTED.swap(false, Ordering::AcqRel)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onInterrupted(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
) {
    if let Some(tap) = RECORDING.lock().ok().as_deref().and_then(Option::as_ref) {
        tap.disarm();
        INTERRUPTED.store(true, Ordering::Release);
    }
}

/// `onPause`, before Android pauses the app thread, which then runs no frame until the app is back: the frame that
/// writes the song's unsaved changes ([`crate::project_files::leave`]) runs first, waited for up to half a second.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onLeaving(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
) {
    crate::project_files::leave();
    // ponytail: polled every 5 ms; a condvar if the wait ever shows.
    for _ in 0..100 {
        if !crate::project_files::leaving() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Back was pressed (Android 13 and up hand it to `HoneydewActivity`'s back callback, not as a key) and waits for
/// the next frame ([`take_back`]), which [`BACK_WAKE`] asks for.
static BACK: AtomicBool = AtomicBool::new(false);
static BACK_WAKE: std::sync::OnceLock<eframe::egui::Context> = std::sync::OnceLock::new();

/// Back was pressed since the last call. `ctx` is the context a later press wakes.
pub fn take_back(ctx: &eframe::egui::Context) -> bool {
    BACK_WAKE.get_or_init(|| ctx.clone());
    BACK.swap(false, Ordering::AcqRel)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onBack(
    _env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
) {
    BACK.store(true, Ordering::Release);
    if let Some(ctx) = BACK_WAKE.get() {
        ctx.request_repaint();
    }
}

/// Android sends Back to the activity's back callback (Android 13 and up, `HoneydewActivity.onCreate`): its key event,
/// which comes too, is then not a second press.
pub fn back_callback() -> bool {
    AndroidApp::sdk_version() >= 33
}

/// The app is quitting: Back's `Exit` (Honeydew change, #147), once the app's own exit wrote what it keeps, or a start
/// that failed. The activity finishes with its task, and the process ends with it (`HoneydewActivity.quit`): an app
/// thread starts once per process, as winit makes one event loop per process. The window event the finish brings (its
/// focus lost) is what ends eframe's loop once the app has closed.
pub fn quit() {
    let quit =
        with_activity(|env, activity| env.call_method(activity, "quit", "()V", &[]).map(drop));
    if let Err(err) = quit {
        eprintln!("could not quit: {err}");
    }
}

/// What a document pick finishes with: the copy of the picked file, an error, or `None` when it was cancelled.
pub type Picked = Option<Result<PathBuf, String>>;
/// What a folder pick finishes with: each file in the picked folder or below, as its path from the folder's parent
/// (`Drums/Kit/Kick.wav`) and its document URI; an error; or `None` when it was cancelled.
pub type PickedFolder = Option<Result<Vec<(String, String)>, String>>;
/// Where a Java call's result goes once it comes, on a Java thread.
type Waiting<T> = Mutex<Option<Box<dyn FnOnce(T) + Send>>>;
static PICKING: Waiting<Picked> = Mutex::new(None);
static PICKING_FOLDER: Waiting<PickedFolder> = Mutex::new(None);
static COPYING: Waiting<Option<String>> = Mutex::new(None);

fn finish<T>(waiting: &Waiting<T>, result: T) {
    let done = waiting.lock().ok().and_then(|mut done| done.take());
    if let Some(done) = done {
        done(result);
    }
}

/// A Java string, `None` for `null`.
fn text(env: &mut jni::JNIEnv<'_>, s: &jni::objects::JString<'_>) -> Option<String> {
    (!s.is_null()).then(|| env.get_string(s).map(String::from).unwrap_or_default())
}

/// Opens the system document picker (`HoneydewActivity.openDocument`); `done` gets the pick, copied into the app's
/// cache (at most `max_bytes` + 1 bytes), on a Java thread.
pub fn pick_document(max_bytes: u64, done: impl FnOnce(Picked) + Send + 'static) {
    *PICKING.lock().expect("picker lock") = Some(Box::new(done));
    let max = jni::sys::jlong::try_from(max_bytes).unwrap_or(jni::sys::jlong::MAX - 1);
    let opened = with_activity(|env, activity| {
        env.call_method(activity, "openDocument", "(J)V", &[max.into()])
            .map(drop)
    });
    if let Err(err) = opened {
        finish(&PICKING, Some(Err(err)));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onDocumentPicked(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    path: jni::objects::JString<'_>,
    error: jni::objects::JString<'_>,
) {
    let picked = match (text(&mut env, &path), text(&mut env, &error)) {
        (Some(path), _) => Some(Ok(path.into())),
        (None, Some(error)) => Some(Err(error)),
        (None, None) => None,
    };
    finish(&PICKING, picked);
}

/// Opens the system folder picker (`HoneydewActivity.openFolder`); `done` gets the files of the folder picked, listed
/// on a Java thread.
pub fn pick_folder(done: impl FnOnce(PickedFolder) + Send + 'static) {
    *PICKING_FOLDER.lock().expect("picker lock") = Some(Box::new(done));
    let opened = with_activity(|env, activity| {
        env.call_method(activity, "openFolder", "()V", &[])
            .map(drop)
    });
    if let Err(err) = opened {
        finish(&PICKING_FOLDER, Some(Err(err)));
    }
}

/// `files` alternates a path and its URI, each ending in `\0` (no name holds one).
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onFolderPicked(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    files: jni::objects::JString<'_>,
    error: jni::objects::JString<'_>,
) {
    let picked = match (text(&mut env, &files), text(&mut env, &error)) {
        (Some(files), _) => {
            let parts: Vec<&str> = files.split_terminator('\0').collect();
            let pairs = parts
                .chunks_exact(2)
                .map(|p| (p[0].to_owned(), p[1].to_owned()));
            Some(Ok(pairs.collect()))
        }
        (None, Some(error)) => Some(Err(error)),
        (None, None) => None,
    };
    finish(&PICKING_FOLDER, picked);
}

/// Copies each file `(document URI, user file)` on a Java thread (`HoneydewActivity.copyFiles`); `done` gets `None`
/// once all are in, else why the copy stopped.
pub fn copy_files(files: &[(String, PathBuf)], done: impl FnOnce(Option<String>) + Send + 'static) {
    *COPYING.lock().expect("copy lock") = Some(Box::new(done));
    let list: String = (files.iter())
        .map(|(from, to)| format!("{from}\0{}\0", to.display()))
        .collect();
    let started = with_activity(|env, activity| {
        let list = env.auto_local(env.new_string(list)?);
        env.call_method(
            activity,
            "copyFiles",
            "(Ljava/lang/String;)V",
            &[jni::objects::JValue::Object(list.as_ref())],
        )
        .map(drop)
    });
    if let Err(err) = started {
        finish(&COPYING, Some(err));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onFilesCopied(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    error: jni::objects::JString<'_>,
) {
    finish(&COPYING, text(&mut env, &error));
}

/// Asks the Activity for a screen orientation (`ActivityInfo.SCREEN_ORIENTATION_*`, from
/// `Settings::android_orientation`). The window then turns and resizes like a rotation (the manifest's `configChanges`
/// keep the Activity), and the next frame lays out at the new size. A failure is only logged.
///
/// PR #87: the Activity posts the request to its UI thread itself (`HoneydewActivity.requestOrientation`): changing a
/// window's orientation from the app's own thread is not the UI thread's to do, and on some devices it wedges the
/// window until the app is killed.
pub fn request_orientation(orientation: i32) {
    let requested = with_activity(|env, activity| {
        env.call_method(
            activity,
            "requestOrientation",
            "(I)V",
            &[orientation.into()],
        )
        .map(drop)
    });
    if let Err(err) = requested {
        eprintln!("screen orientation not set: {err}");
    }
}

/// Opens `folder`, in the user folder, in the system Files app (`HoneydewActivity.showFolder`, through the app's
/// documents provider, `HoneydewDocuments`), which itself tells the user when no app can.
pub fn show_folder(folder: &std::path::Path) -> Result<(), String> {
    with_activity(|env, activity| {
        let path = env.auto_local(env.new_string(folder.to_string_lossy())?);
        env.call_method(
            activity,
            "showFolder",
            "(Ljava/lang/String;)V",
            &[jni::objects::JValue::Object(path.as_ref())],
        )
        .map(drop)
    })
}

/// `Send` (#72): `files`, in the user folder, to the system's chooser as `mime` (`HoneydewActivity.share`), each by
/// its document in `HoneydewDocuments` with a read grant only. Why not, when one is not in the user folder.
pub fn share(files: &[PathBuf], mime: &str) -> Result<(), String> {
    let list: String = files.iter().map(|f| format!("{}\0", f.display())).collect();
    let mut failed = None;
    with_activity(|env, activity| {
        let list = env.auto_local(env.new_string(list)?);
        let mime = env.auto_local(env.new_string(mime)?);
        let why = env.call_method(
            activity,
            "share",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[
                jni::objects::JValue::Object(list.as_ref()),
                jni::objects::JValue::Object(mime.as_ref()),
            ],
        )?;
        let why = env.auto_local(jni::objects::JString::from(why.l()?));
        failed = text(env, &why);
        Ok(())
    })?;
    failed.map_or(Ok(()), Err)
}

/// The app may read the phone's whole storage, for the library folders (Honeydew change, #144, #155, #165): All files
/// access from Android 11 up, the storage permission before (`HoneydewActivity.allFiles`).
pub fn all_files_access() -> bool {
    let mut granted = false;
    let asked = with_activity(|env, activity| {
        granted = env.call_method(activity, "allFiles", "()Z", &[])?.z()?;
        Ok(())
    });
    asked.is_ok() && granted
}

/// Opens the system's All files access screen for the app, or before Android 11 asks for the storage permission
/// (`HoneydewActivity.askAllFiles`). SETTINGS reads the answer again as it shows ([`all_files_access`]).
pub fn ask_all_files_access() {
    let asked = with_activity(|env, activity| {
        env.call_method(activity, "askAllFiles", "()V", &[])
            .map(drop)
    });
    if let Err(err) = asked {
        eprintln!("all files access not asked: {err}");
    }
}

/// A library folder picked ([`pick_library_folder`]): its path, or why there is none, until [`take_library_folder`].
static LIBRARY_FOLDER: Mutex<Option<Result<String, String>>> = Mutex::new(None);

/// Opens the system folder picker for a library folder (`HoneydewActivity.openLibraryFolder`): its path on the phone
/// comes to [`take_library_folder`]; a cancel brings nothing.
pub fn pick_library_folder() {
    let opened = with_activity(|env, activity| {
        env.call_method(activity, "openLibraryFolder", "()V", &[])
            .map(drop)
    });
    if let Err(err) = opened {
        *LIBRARY_FOLDER.lock().expect("library folder lock") = Some(Err(err));
    }
}

/// The library folder picked since the last call: its path, or why it has none (another app's folder).
pub fn take_library_folder() -> Option<Result<String, String>> {
    LIBRARY_FOLDER.lock().ok()?.take()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_daijro_honeydew_HoneydewActivity_onLibraryFolderPicked(
    mut env: jni::JNIEnv<'_>,
    _class: jni::objects::JClass<'_>,
    path: jni::objects::JString<'_>,
    error: jni::objects::JString<'_>,
) {
    let picked = match (text(&mut env, &path), text(&mut env, &error)) {
        (Some(path), _) => Ok(path),
        (None, Some(error)) => Err(error),
        (None, None) => return,
    };
    if let Ok(mut held) = LIBRARY_FOLDER.lock() {
        *held = Some(picked);
    }
}

/// The network the phone is on: the sound library's download waits for an unmetered one (`update`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    /// None, or none that reaches the internet.
    None,
    /// Wi-Fi or Ethernet.
    Unmetered,
    /// Mobile data, or a hotspot.
    Metered,
}

/// The network the phone is on (`HoneydewActivity.network`).
pub fn network() -> Network {
    let mut kind = 0;
    let asked = with_activity(|env, activity| {
        kind = env.call_method(activity, "network", "()I", &[])?.i()?;
        Ok(())
    });
    match (asked, kind) {
        (Ok(()), 1) => Network::Unmetered,
        (Ok(()), 2) => Network::Metered,
        _ => Network::None,
    }
}

/// Downloads `url` into the file at `path`, going on from the bytes it holds (`HoneydewActivity.download`), on this
/// thread, which it blocks for as long: `None` once it is in, else why not (`offline` without a network).
pub fn download(url: &str, path: &str) -> Option<String> {
    let mut failed = None;
    let called = with_activity_unlocked(|env, activity| {
        let url = env.auto_local(env.new_string(url)?);
        let path = env.auto_local(env.new_string(path)?);
        let why = env.call_method(
            activity,
            "download",
            "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
            &[
                jni::objects::JValue::Object(url.as_ref()),
                jni::objects::JValue::Object(path.as_ref()),
            ],
        )?;
        let why = env.auto_local(jni::objects::JString::from(why.l()?));
        failed = text(env, &why);
        Ok(())
    });
    called.err().or(failed)
}

/// The bytes free for the app's files (`HoneydewActivity.usableSpace`): what the sounds' copy out of the full APK
/// checks first (`update`).
pub fn usable_space() -> Option<u64> {
    let mut free = -1;
    with_activity(|env, activity| {
        free = env.call_method(activity, "usableSpace", "()J", &[])?.j()?;
        Ok(())
    })
    .ok()?;
    u64::try_from(free).ok()
}

/// Where an update's APK downloads to (`update`): `update` in the app's files, which `HoneydewUpdate` serves to the
/// system's installer.
pub fn update_dir() -> Option<PathBuf> {
    Some(data_dir()?.join("update"))
}

/// Hands the APK at `path`, in [`update_dir`], to the system's installer (`HoneydewActivity.installApk`): `false` when
/// the app may not install apps yet, and the setting that allows it opened instead.
pub fn install_apk(path: &std::path::Path) -> Result<bool, String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = name.ok_or("no APK")?;
    let mut opened = false;
    with_activity(|env, activity| {
        let name = env.auto_local(env.new_string(&name)?);
        let args = [jni::objects::JValue::Object(name.as_ref())];
        opened = (env.call_method(activity, "installApk", "(Ljava/lang/String;)Z", &args)?).z()?;
        Ok(())
    })?;
    Ok(opened)
}

/// Android gives each install an absolute, private data directory; no storage permission is needed.
pub fn data_dir() -> Option<PathBuf> {
    ACTIVITY
        .lock()
        .ok()?
        .as_ref()?
        .internal_data_path()
        .filter(|path| path.is_absolute())
}

/// The app's external files folder (`Android/data/<package>/files`), which a computer sees over USB: the user folder
/// (`ui::main_menu::user_dir`). No storage permission is needed either.
pub fn external_dir() -> Option<PathBuf> {
    ACTIVITY
        .lock()
        .ok()?
        .as_ref()?
        .external_data_path()
        .filter(|path| path.is_absolute())
}

/// Assets are opened separately on each reader thread, so no non-thread-safe asset handle is shared.
pub fn asset(path: &str) -> Option<Asset> {
    let name = CString::new(path).ok()?;
    ACTIVITY.lock().ok()?.as_ref()?.asset_manager().open(&name)
}

pub fn asset_bytes(path: &str, limit: usize) -> Option<Vec<u8>> {
    let mut asset = asset(path)?;
    if asset.length() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    asset.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Unpack the CLAP plugins shipped in `assets/clap/*.clap` (and the Gridline editor's fonts) into two places: the
/// app's external files dir (`Android/data/<package>/files/clap`), which a computer sees over USB, as the readable
/// copy; and the private data dir (`files/clap`), from which the plugin is loaded — Android does not let an app
/// load a native library from the shared-storage mount. Both copies are written from the assets on every start.
pub fn install_clap_plugins() {
    let external = external_dir().map(|d| d.join("clap"));
    let Some(private) = data_dir().map(|d| d.join("clap")) else {
        return;
    };
    let unpack = |src: &str, dest: &std::path::Path| {
        let Some(mut a) = asset(src) else {
            return;
        };
        let len = a.length();
        let mut bytes = Vec::with_capacity(len as usize);
        if a.read_to_end(&mut bytes).is_err() {
            return;
        }
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(dest, &bytes);
    };
    // One file in the private `clap` dir (the loaded copy) and a mirror in the external one.
    let write_both = |src: &str, rel: &str| {
        unpack(src, &private.join(rel));
        if let Some(ext) = &external {
            unpack(src, &ext.join(rel));
        }
    };
    write_both("clap/ds_gridline.clap", "ds_gridline.clap");
    // The Gridline editor's fonts live beside the plugin file (`<clap dir>/assets/fonts`), which the
    // plugin finds by its own path; without them it falls back to the built-in ImGui font.
    for font in [
        "Inter-Regular.ttf",
        "Inter-SemiBold.ttf",
        "Inter-Bold.ttf",
        "Inter-Italic.ttf",
        "JetBrainsMono-Regular.ttf",
        "JetBrainsMono-Bold.ttf",
        // DS Studio: the Chinese glyphs of the editor's hosted menus (a subset of the system CJK font).
        "DSCJK.ttf",
    ] {
        write_both(
            &format!("gridline/fonts/{font}"),
            &format!("assets/fonts/{font}"),
        );
    }
}

/// Called by android-activity's NativeActivity glue, on its app thread.
#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    crate::android_text::reset();
    *ACTIVITY.lock().expect("activity lock") = Some(app.clone());
    if let Some(index) = asset_bytes(
        "content/index.json",
        crate::content::bundle::MAX_INDEX_BYTES,
    )
    .and_then(|bytes| crate::content::bundle::Index::parse(&bytes))
    {
        crate::content::bundle::install(index);
    }
    install_clap_plugins();
    crate::plugins::aap::startup();
    let options = eframe::NativeOptions {
        android_app: Some(app),
        viewport: eframe::egui::ViewportBuilder::default().with_app_id("dev.daijro.honeydew"),
        ..Default::default()
    };
    if let Err(err) = eframe::run_native(
        crate::APP_NAME,
        options,
        Box::new(|cc| Ok(Box::new(crate::app::HoneydewApp::new(cc)))),
    ) {
        eprintln!("Honeydew could not start: {err}");
    }
    quit();
    crate::android_text::reset();
    *ACTIVITY.lock().expect("activity lock") = None;
}

/// [`with_activity`] for a call that blocks (a download): the activity lock is not held through it, and a global
/// reference keeps the activity object alive.
fn with_activity_unlocked(
    f: impl FnOnce(&mut jni::JNIEnv<'_>, &jni::objects::JObject<'_>) -> jni::errors::Result<()>,
) -> Result<(), String> {
    let (vm, activity) = {
        let held = ACTIVITY.lock().map_err(|err| err.to_string())?;
        let app = held.as_ref().ok_or("No Android Activity")?;
        // SAFETY: as in `with_activity`, while the lock is held.
        let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) }
            .map_err(|err| err.to_string())?;
        let object = unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr().cast()) };
        let env = vm.attach_current_thread().map_err(|err| err.to_string())?;
        let global = env.new_global_ref(&object).map_err(|err| err.to_string())?;
        drop(env);
        (vm, global)
    };
    let mut env = vm.attach_current_thread().map_err(|err| err.to_string())?;
    let result = f(&mut env, activity.as_obj()).map_err(|err| err.to_string());
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result
}

/// Runs a JNI call while the matching Activity remains alive.
pub fn with_activity(
    f: impl FnOnce(&mut jni::JNIEnv<'_>, &jni::objects::JObject<'_>) -> jni::errors::Result<()>,
) -> Result<(), String> {
    let activity = ACTIVITY.lock().map_err(|err| err.to_string())?;
    let app = activity.as_ref().ok_or("No Android Activity")?;
    // SAFETY: AndroidApp keeps the VM and this unowned global reference alive for the call.
    let vm =
        unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) }.map_err(|err| err.to_string())?;
    let object = unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr().cast()) };
    let mut env = vm.attach_current_thread().map_err(|err| err.to_string())?;
    let result = f(&mut env, &object).map_err(|err| err.to_string());
    if result.is_err() {
        let _ = env.exception_clear();
    }
    result
}
