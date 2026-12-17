//! The real app link for a DW Sampler: a song's DW module with its `PRMS` and `CSTM`, a `.dwp` picked in place of its
//! program, the sample cache with disk streaming, and the song engine rendering live keys.
//!
//! usage: dwengine [--flm <song.flm> <channel name> <instance id>] [--params <0..1 pitch>] <file.dwp> <key> [key ...]
//!
//! Without `--flm` it builds a new project's DW Sampler (the first channel's first module) with that program.

use std::path::PathBuf;
use std::sync::Arc;

use honeydew::audio_engine::SongAudioEngine;
use honeydew::flm;
use honeydew::flm::chunk::ContentPath;
use honeydew::sample_cache::SampleCache;
use honeydew::song::{ChannelKind, Song, SynthKind};
use honeydew_audio::device::AudioRenderer;
use honeydew_audio::dwp::Cstm;

fn rate() -> f32 {
    std::env::var("DW_RATE")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(44_100.0)
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
}

/// Fundamental by autocorrelation over a 16384-frame window starting at `from`.
fn pitch(x: &[f32], from: usize) -> Option<f64> {
    let window = 16_384usize.min(x.len().saturating_sub(from));
    if window < 2048 {
        return None;
    }
    let seg = &x[from..from + window];
    let mean = seg.iter().map(|v| f64::from(*v)).sum::<f64>() / window as f64;
    let seg: Vec<f64> = seg.iter().map(|v| f64::from(*v) - mean).collect();
    let mut best = (0usize, 0.0f64);
    let low = (f64::from(rate()) / 2000.0) as usize;
    let high = (f64::from(rate()) / 30.0) as usize;
    for lag in low..high.min(window / 2) {
        let mut num = 0.0;
        let mut den = 0.0;
        for i in 0..window - lag {
            num += seg[i] * seg[i + lag];
            den += seg[i] * seg[i] + seg[i + lag] * seg[i + lag];
        }
        let corr = 2.0 * num / den.max(1e-12);
        if corr > best.1 {
            best = (lag, corr);
        }
    }
    (best.1 > 0.5).then(|| f64::from(rate()) / best.0 as f64)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut song = Song::default();
    let mut channel = 1;
    let mut module_at = 0;
    let mut pitch_param = None;
    let mut i = 0;
    if args[i] == "--flm" {
        let bytes = std::fs::read(&args[i + 1]).expect("read flm");
        song = flm::read(&bytes).expect("flm");
        let name = &args[i + 2];
        channel = song
            .channels
            .iter()
            .position(|c| c.name == *name)
            .expect("a channel with that name");
        let id: i32 = args[i + 3].parse().expect("instance id");
        module_at = song.channels[channel]
            .rack
            .modules
            .iter()
            .position(|m| m.type_id == 1 && m.instance_id == id)
            .expect("a DW Sampler with that instance id");
        i += 4;
    } else {
        song.add_channel(ChannelKind::Synth(SynthKind::DwSampler));
    }
    if std::env::var_os("DW_UNMUTE").is_some() {
        song.channels[channel].params.0[2] = 0.0;
    }
    if args[i] == "--params" {
        pitch_param = args[i + 1].parse().ok();
        i += 2;
    }
    let dwp = args[i].clone();
    let keys: Vec<u8> = args[i + 1..]
        .iter()
        .filter(|a| !a.starts_with("--"))
        .filter_map(|s| s.parse().ok())
        .collect();
    println!(
        "rack {:?}",
        song.channels[channel]
            .rack
            .modules
            .iter()
            .map(|m| (m.type_id, m.instance_id))
            .collect::<Vec<_>>()
    );
    println!("channel params {:?}", song.channels[channel].params.0);
    let module = song.channels[channel].rack.modules[module_at].clone();
    println!(
        "module {:?} params {:?}\n  midi {:?}",
        module.instance_id,
        module.params,
        Cstm::read(module.file.custom_data.as_deref().unwrap_or_default()).midi
    );

    // As a pick writes it: a PATh to the picked file, its Attack/Release floats and the user-sample root, the MIDI kept.
    let file = ContentPath::Plain(
        std::fs::canonicalize(&dwp)
            .expect("canonical")
            .to_string_lossy()
            .into_owned(),
    );
    let dwp_bytes = std::fs::read(&dwp).expect("read dwp");
    let (init_a, init_r) = {
        let init = module.program_init();
        (init[0], init[1])
    };
    let text = match &file {
        ContentPath::Plain(text) => text.clone(),
        _ => unreachable!(),
    };
    let mut payload = (text.len() as u32).to_le_bytes().to_vec();
    payload.extend(text.as_bytes());
    payload.extend(init_a.to_le_bytes());
    payload.extend(init_r.to_le_bytes());
    payload.push(100);
    let blob = [
        b"10WDPATh".as_slice(),
        &(payload.len() as u32).to_le_bytes(),
        &payload,
    ]
    .concat();
    let target = &mut song.channels[channel].rack.modules[module_at];
    target.file.custom_data = Some(blob);
    if let Some(pitch) = pitch_param {
        target.params[3] = pitch;
    }

    // The app's load: a `.dwp` with zones sets Attack and Release from its last zone, then its `PATh` floats.
    let read = {
        let (bytes, want) = (dwp_bytes.clone(), file.clone());
        move |p: &ContentPath| (*p == want).then(|| bytes.clone())
    };
    let program_bytes = read(&file);
    if let Some((attack, release)) = program_bytes
        .as_deref()
        .and_then(honeydew_audio::dwp::read)
        .and_then(|zones| zones.last().map(|z| z.zone.attack_release()))
    {
        let params = &mut song.channels[channel].rack.modules[module_at].params;
        params[1] = attack.clamp(0.0, 1.0);
        params[2] = release.clamp(0.0, 1.0);
    }
    let module = &song.channels[channel].rack.modules[module_at];
    println!(
        "after load: params[1..=4] {:?} path {:?}",
        &module.params[1..=4],
        Cstm::read(module.file.custom_data.as_deref().unwrap())
            .program
            .as_ref()
            .map(|p| (p.init, p.root))
    );

    let disk = {
        let (want, path) = (file.clone(), PathBuf::from(&text));
        Arc::new(move |p: &ContentPath| (*p == want).then(|| path.clone()))
            as Arc<dyn Fn(&ContentPath) -> Option<PathBuf> + Send + Sync>
    };
    let mut cache = match std::env::var("DW_MAX_MB").ok().and_then(|v| v.parse::<usize>().ok()) {
        Some(mb) => SampleCache::with_max_bytes(mb << 20),
        None => SampleCache::default(),
    };
    cache.set_disk(Some(disk));
    cache.load(&song, &read);
    let program = cache.program(&file);
    println!(
        "cache program: {:?} zones, {} disk, roots {:?}",
        program.as_ref().map(|p| p.len()),
        program.as_ref().map(|p| p.iter().filter(|(_, k)| matches!(cache.pcm(k), Some(honeydew_audio::stream::Pcm::Disk(_)))).count()).unwrap_or(0),
        program
            .as_ref()
            .map(|p| p.iter().take(3).map(|(z, _)| z.root).collect::<Vec<_>>())
    );

    if let Some(program) = &program {
        for &key in &keys {
            let zones: Vec<_> = program
                .iter()
                .enumerate()
                .filter(|(_, (z, _))| z.key_low <= key && key <= z.key_high)
                .map(|(i, (z, k))| (i, z.root, format!("{k:?}")))
                .collect();
            println!("key {key}: {} zones {zones:?}", zones.len());
        }
    }
    let mut engine = SongAudioEngine::with_samples(&song, rate(), &cache).expect("engine");
    engine.set_live_lane(channel, true);
    engine.play();
    for &key in &keys {
        engine.note_on(channel, key, 0.8);
        let mut output = vec![0.0; (rate() as usize) * 2];
        if std::env::var_os("DW_SLOW").is_some() {
            for block in output.chunks_mut(1024) {
                engine.render(block, 2);
                std::thread::sleep(std::time::Duration::from_millis(4));
            }
        } else {
            engine.render(&mut output, 2);
        }
        let left: Vec<f32> = output.chunks(2).map(|f| f[0]).collect();
        let f0 = pitch(&left, 4410);
        println!(
            "key {key}: f0={:?} rms={:.4} peak={:.3}",
            f0.map(|f| format!("{f:.2}")),
            rms(&left),
            left.iter().fold(0.0f32, |a, b| a.max(b.abs()))
        );
        engine.note_off(channel, key);
        let mut silence = vec![0.0; (rate() as usize / 2) * 2];
        engine.render(&mut silence, 2);
    }
}
