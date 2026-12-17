//! Offline render of one channel of a real project, with its DW Sampler program, and a dip analysis of the result.
//!
//! The song is opened through [`ProjectFiles`], so `@L@` (the user folder) resolves as the app's does: the program is
//! copied to the temp user folder at the path the song names. Every other channel is emptied (its lanes, modules and
//! kit), so only the wanted channel and the MASTER rack sound.
//!
//! usage: render_violin <song.flm> <channel> <dwp-file> <seconds> <out.wav>

use std::path::Path;

use honeydew::audio_engine::SongAudioEngine;
use honeydew::flm;
use honeydew::flm::chunk::ContentPath;
use honeydew::project_files::ProjectFiles;
use honeydew::sample_cache::{self, SampleCache};
use honeydew_audio::device::AudioRenderer;
use honeydew_audio::wav_writer::float32_wav;

fn rate() -> f64 {
    std::env::var("RENDER_RATE")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(44_100.0)
}
const RATE_DEFAULT: f64 = 44_100.0;
/// The temp user folder the program goes into (`HOME`), so the app's own `@L@` resolution is the one under test.
const HOME: &str = "/tmp/hdhome";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let song_path = args.get(1).expect("usage: render_violin <song.flm> <ch> <dwp> <secs> <out.wav>");
    let channel: usize = args.get(2).and_then(|c| c.parse().ok()).expect("channel");
    let dwp = args.get(3).expect("dwp path");
    let seconds: f64 = args
        .get(4)
        .and_then(|s| s.parse().ok())
        .unwrap_or(110.0);
    let out_path = args.get(5).cloned().unwrap_or("/tmp/render.wav".into());

    // The user folder is `$HOME/Documents/Honeydew` (or the XDG documents folder): a temp one, so nothing of the
    // user's is touched and `@L@` points where we copy the program.
    std::fs::create_dir_all(HOME).unwrap();
    // SAFETY: before any other thread is started and before `ProjectFiles` reads the environment.
    unsafe { std::env::set_var("HOME", HOME) };
    let files = ProjectFiles::default();
    let user = files.user_dir().expect("a user folder").to_owned();
    println!("user folder {}", user.display());

    let bytes = std::fs::read(song_path).expect("read flm");
    let mut song = flm::read(&bytes).expect("flm");
    println!(
        "song {:?}: {} channels, tempo {} BPM, ch {channel} {:?}",
        song.title, song.channels.len(), song.tempo_bpm, song.channels[channel].name
    );
    let bpm = song.tempo_bpm;

    // Where the song's `@L@` program path lands: the reader's own path, made to exist.
    let program = song.channels[channel]
        .rack
        .modules
        .iter()
        .find(|m| m.type_id == 1)
        .and_then(|m| {
            let cstm = honeydew_audio::dwp::Cstm::read(m.file.custom_data.as_deref().unwrap_or(&[]));
            let p = cstm.program.as_ref()?;
            let raw = [&(p.path.len() as u32).to_le_bytes()[..], &p.path].concat();
            let mut cursor = honeydew::flm::chunk::Cursor::new(&raw, "CSTM");
            cursor.content_path32().ok()
        });
    // A module with its own zones in the project file (`CSTM`) has no program file to place.
    if let Some(program) = &program {
        let Some(target) = files.resolve(program) else {
            panic!("the program path {program:?} does not resolve");
        };
        println!("program path {program:?}\n  -> {}", target.display());
        if !target.is_file() {
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(dwp, &target).expect("copy the program");
            println!("  copied {}", Path::new(dwp).display());
        }
        let size = std::fs::metadata(&target).unwrap().len();
        println!("  {} bytes on disk", size);
    } else {
        println!("no program file: the module's zones are in the project");
    }

    let mut cache = SampleCache::default();
    cache.set_disk(sample_cache::disk_locator(&files));
    let read = sample_cache::reader(&files);
    cache.load(&song, &read);
    println!("cache: missing {}", cache.missing().count());
    for key in cache.missing().take(8) {
        println!("  missing {key:?}");
    }
    if let Some(zones) = program.as_ref().and_then(|p| cache.program(p)) {
        println!("program: {} zones", zones.len());
        for (z, _) in zones.iter().take(6) {
            println!(
                "  zone root {} keys {}-{} vel {}-{} loop {}..{}",
                z.root, z.key_low, z.key_high, z.vel_low, z.vel_high, z.loop_start, z.loop_end
            );
        }
    } else {
        println!("program: none (own zones)");
    }

    // Its routing: bus, output, sends.
    for (ci, ch) in song.channels.iter().enumerate() {
        if ci != channel && ch.file.sends.is_empty() {
            continue;
        }
        println!(
            "ch {ci} {:?} bus_id {} output_bus {} sends {:?}",
            ch.name, ch.bus_id, ch.output_bus, ch.file.sends
        );
    }
    // Only the wanted channel plays (and MASTER, for its effects): the others keep no lanes, modules or kit.
    let solo = std::env::var_os("RENDER_FULL").is_none();
    println!("solo {solo}");
    for (ci, ch) in song.channels.iter_mut().enumerate() {
        if !solo || ci == channel || ci == 0 {
            continue;
        }
        ch.lanes.clear();
        ch.rack.modules.clear();
        ch.drum_kit = None;
    }
    // The channel's own notes, at 150 BPM: where the sampler is told to start each voice.
    let mut note_ons: Vec<(f64, u8, u8, f64)> = Vec::new();
    for lane in &song.channels[channel].lanes {
        for clip in &lane.clips {
            for event in &clip.events {
                if let honeydew::song::Event::Note {
                    pos,
                    len_beats,
                    key,
                    velocity,
                    ..
                } = event
                {
                    let beat = clip.start_tick as f64 / 128.0 + *pos as f64 / 128.0;
                    note_ons.push((beat * 60.0 / bpm, *key, *velocity, *len_beats * 60.0 / bpm));
                }
            }
        }
    }
    note_ons.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("\nnote_on ({} from the lane):", note_ons.len());
    for (n, (sec, key, vel, len)) in note_ons.iter().enumerate() {
        let gap = if n == 0 {
            0.0
        } else {
            sec - note_ons[n - 1].0
        };
        println!(
            "  #{n:2} {sec:7.3}s key {key:3} vel {vel:3} len {len:5.2}s gap {gap:6.3}s"
        );
    }

    let frames = (seconds * rate()) as usize;
    // The sampler's own account of each voice's rate and loop (`crates/audio`'s debug log).
    honeydew_audio::set_debug_log("/tmp/render_debug.log".into());
    let _ = std::fs::remove_file("/tmp/render_debug.log");
    let mut engine = SongAudioEngine::with_samples(&song, rate() as f32, &cache).expect("engine");
    engine.play();
    let mut left = vec![0.0f32; frames];
    let mut right = vec![0.0f32; frames];
    let block = 1024;
    let mut done = 0;
    let mut scratch = vec![0.0f32; block * 2];
    while done < frames {
        let n = block.min(frames - done);
        scratch[..n * 2].fill(0.0);
        engine.render(&mut scratch[..n * 2], 2);
        for i in 0..n {
            left[done + i] = scratch[i * 2];
            right[done + i] = scratch[i * 2 + 1];
        }
        done += n;
    }
    let peak = left
        .iter()
        .chain(&right)
        .fold(0.0f32, |a, b| a.max(b.abs()));
    println!("\nrendered {seconds}s, peak {peak:.4}");
    std::fs::write(&out_path, float32_wav(rate() as u32, &[&left, &right])).expect("write wav");
    println!("wrote {out_path}");

    analyse(&left, &right, &note_ons, rate());
}

/// The 1 ms envelope of the mix (each channel's peak), then the runs where it falls below 20% of the local median
/// (the median over ±`HALF` windows), ignoring silence.
fn analyse(left: &[f32], right: &[f32], note_ons: &[(f64, u8, u8, f64)], rate: f64) {
    let win = (rate / 1000.0).round() as usize; // 1 ms
    const HALF: usize = 100; // ±100 ms
    const QUIET: f32 = 1e-3; // the local median below this: silence, no dip
    let windows = left.len() / win;
    let mut env = Vec::with_capacity(windows);
    for w in 0..windows {
        let (l, r) = (&left[w * win..(w + 1) * win], &right[w * win..(w + 1) * win]);
        let peak = l
            .iter()
            .chain(r)
            .fold(0.0f32, |a, b| a.max(b.abs()));
        env.push(peak);
    }
    let mut sorted = Vec::with_capacity(HALF * 2);
    let mut dips: Vec<(f64, f64, f32, f32)> = Vec::new(); // start, end, env, median
    let mut run: Option<(usize, usize, f32, f32)> = None;
    for (w, &e) in env.iter().enumerate() {
        sorted.clear();
        sorted.extend_from_slice(&env[w.saturating_sub(HALF)..(w + HALF).min(env.len())]);
        sorted.sort_by(f32::total_cmp);
        let median = sorted[sorted.len() / 2];
        let dip = median > QUIET && e < 0.2 * median;
        match (&mut run, dip) {
            (None, true) => run = Some((w, w + 1, e, median)),
            (Some(r), true) => {
                r.1 = w + 1;
                r.2 = r.2.min(e);
                r.3 = r.3.max(median);
            }
            (Some(r), false) => {
                dips.push((r.0 as f64 / 1000.0, r.1 as f64 / 1000.0, r.2, r.3));
                run = None;
            }
            (None, false) => {}
        }
    }
    if let Some(r) = run {
        dips.push((r.0 as f64 / 1000.0, r.1 as f64 / 1000.0, r.2, r.3));
    }
    println!("\ndips (1 ms envelope < 20% of the ±100 ms median): {}", dips.len());
    for (n, (start, end, e, median)) in dips.iter().enumerate() {
        let gap = if n == 0 { 0.0 } else { start - dips[n - 1].0 };
        // A note_on within 30 ms of the dip's start (or a note that sounds over it)?
        let near = note_ons
            .iter()
            .filter(|(sec, ..)| *sec >= start - 0.03 && *sec <= end + 0.03)
            .count();
        let sounding = note_ons
            .iter()
            .filter(|(sec, _, _, len)| *sec <= *start && *start < sec + len)
            .count();
        println!(
            "  #{n:2} {start:8.3}s..{end:8.3}s  {:.1} ms  env {e:.5} median {median:.5}  gap {gap:7.3}s  note_ons near {near} sounding {sounding}",
            (end - start) * 1000.0
        );
    }
    if dips.len() >= 3 {
        println!("  intervals:");
        for pair in dips.windows(2) {
            print!("    {:.3}s", pair[1].0 - pair[0].0);
        }
        println!();
    }
    // The sounding span and its level, for a sanity check of the render.
    let loud: Vec<usize> = (0..env.len())
        .filter(|&w| env[w] > 1e-3)
        .collect();
    if let (Some(first), Some(last)) = (loud.first(), loud.last()) {
        println!(
            "  sound between {:.3}s and {:.3}s ({:.1}s)",
            *first as f64 / 1000.0,
            (*last + 1) as f64 / 1000.0,
            (*last - *first) as f64 / 1000.0
        );
    }
    let silent = env.iter().filter(|e| **e <= 1e-3).count();
    println!(
        "  silent windows {:.1}% of {:.1}s",
        100.0 * silent as f64 / env.len() as f64,
        env.len() as f64 / 1000.0
    );
}

#[allow(dead_code)]
fn content_path(_: &ContentPath) {}
