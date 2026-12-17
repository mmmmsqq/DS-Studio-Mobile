//! The whole real project through the app's cache, as the app loads it: every DW program it names that we have a
//! copy of, then the Kontakt(1) channel's zones and a render of its keys.
//!
//! usage: dwsong <song.flm> <channel name> <key> [key ...]

use std::path::PathBuf;
use std::sync::Arc;

use honeydew::audio_engine::SongAudioEngine;
use honeydew::flm;
use honeydew::flm::chunk::ContentPath;
use honeydew::sample_cache::{SampleCache, SampleKey};
use honeydew_audio::device::AudioRenderer;
use honeydew_audio::stream::Pcm;

const RATE: f32 = 44_100.0;

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
}

fn pitch(x: &[f32], from: usize) -> Option<f64> {
    let window = 16_384usize.min(x.len().saturating_sub(from));
    if window < 2048 {
        return None;
    }
    let seg = &x[from..from + window];
    let mean = seg.iter().map(|v| f64::from(*v)).sum::<f64>() / window as f64;
    let seg: Vec<f64> = seg.iter().map(|v| f64::from(*v) - mean).collect();
    let mut best = (0usize, 0.0f64);
    let low = (f64::from(RATE) / 2000.0) as usize;
    let high = (f64::from(RATE) / 30.0) as usize;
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
    (best.1 > 0.5).then(|| f64::from(RATE) / best.0 as f64)
}

/// Where a program's sample file is on this device, by its file name.
fn copy(name: &str) -> Option<PathBuf> {
    // The DW sounds folder: `DWSONG_SOUNDS` (a directory) or the device's DSH-Go folder.
    let root = std::env::var("DWSONG_SOUNDS").unwrap_or_else(|_| "/sdcard/Download/DSH-Go".into());
    let download = format!("{root}/音色");
    let standard = format!("{root}/音色-标准DWP");
    [format!("{download}/{name}"), format!("{standard}/{name}")]
        .into_iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bytes = std::fs::read(&args[0]).expect("read flm");
    let song = flm::read(&bytes).expect("flm");
    let name = &args[1];
    let channel = song
        .channels
        .iter()
        .position(|c| c.name == *name)
        .expect("a channel with that name");
    let keys: Vec<u8> = args[2..].iter().filter_map(|s| s.parse().ok()).collect();
    println!(
        "channel {channel} {name:?} params {:?} rack {:?}",
        song.channels[channel].params.0,
        song.channels[channel]
            .rack
            .modules
            .iter()
            .map(|m| (m.type_id, m.instance_id))
            .collect::<Vec<_>>()
    );

    let read = |p: &ContentPath| -> Option<Vec<u8>> {
        let text = match p {
            ContentPath::Plain(text) => text.clone(),
            ContentPath::Shorthand { relative, .. } => relative.clone(),
        };
        let name = text.rsplit(['/', '\\']).next()?;
        Some(std::fs::read(copy(name)?).ok()?)
    };
    let disk = Arc::new(|p: &ContentPath| -> Option<PathBuf> {
        let text = match p {
            ContentPath::Plain(text) => text.clone(),
            ContentPath::Shorthand { relative, .. } => relative.clone(),
        };
        let name = text.rsplit(['/', '\\']).next()?;
        copy(name)
    }) as Arc<dyn Fn(&ContentPath) -> Option<PathBuf> + Send + Sync>;
    let mut cache = SampleCache::default();
    cache.set_disk(Some(disk));
    cache.load(&song, &read);
    println!("loaded; missing {:?}", cache.missing().count());

    let module = &song.channels[channel].rack.modules[0];
    println!("module params {:?}", module.params);
    let cstm = honeydew_audio::dwp::Cstm::read(module.file.custom_data.as_deref().unwrap_or_default());
    println!("cstm midi {:?} program {:?}", cstm.midi, cstm.program.as_ref().map(|p| (p.init, p.root)));
    if let Some(program) = cstm.program.as_ref() {
        let raw = [&(program.path.len() as u32).to_le_bytes()[..], program.path].concat();
        let mut cursor = honeydew::flm::chunk::Cursor::new(&raw, "CSTM");
        let path = cursor.content_path32().expect("path");
        if let Some(zones) = cache.program(&path) {
            let disk = zones
                .iter()
                .filter(|(_, key)| matches!(cache.pcm(key), Some(Pcm::Disk(_))))
                .count();
            println!(
                "program: {} zones, {disk} streamed, first roots {:?}",
                zones.len(),
                zones.iter().take(4).map(|(z, _)| (z.root, z.key_low, z.key_high)).collect::<Vec<_>>()
            );
            for &key in &keys {
                let found: Vec<_> = zones
                    .iter()
                    .enumerate()
                    .filter(|(_, (z, _))| z.key_low <= key && key <= z.key_high)
                    .map(|(i, (z, k))| (i, z.root, format!("{k:?}")))
                    .collect();
                let missing = zones
                    .iter()
                    .filter(|(z, _)| z.key_low <= key && key <= z.key_high)
                    .filter(|(_, k)| cache.pcm(k).is_none())
                    .count();
                println!("key {key}: {} zones, {missing} without a sample, {found:?}", found.len());
                for (_, (z, k)) in zones
                    .iter()
                    .enumerate()
                    .filter(|(_, (z, _))| z.key_low <= key && key <= z.key_high)
                    .take(1)
                {
                    if let Some(pcm) = cache.pcm(k) {
                        let data: Vec<f32> = pcm.whole().map(|w| w.left[..(RATE as usize).min(w.left.len())].to_vec()).unwrap_or_default();
                        println!(
                            "  zone sample root={} frames={} rate={} f0={:?} first={:?}",
                            z.root,
                            pcm.frames(),
                            pcm.sample_rate(),
                            pitch(&data, 0).map(|f| format!("{f:.2}")),
                            &data[..4.min(data.len())]
                        );
                    }
                }
            }
            let _ = SampleKey::File(path.clone());
        } else {
            println!("program missing");
        }
    }

    let mut song = song;
    if std::env::var_os("DW_ONLY").is_some() {
        song.channels[channel].rack.modules.truncate(1);
    }
    if std::env::var_os("DW_SOLO").is_some() {
        for (at, ch) in song.channels.iter_mut().enumerate() {
            if at != channel && !(std::env::var_os("DW_MASTER").is_some() && at == 0) {
                ch.rack.modules.clear();
                ch.lanes.clear();
                ch.drum_kit = None;
            }
        }
    }
    println!("song rate {} tempo {}", song.sample_rate, song.tempo_bpm);
    let mut engine = SongAudioEngine::with_samples(&song, RATE, &cache).expect("engine");
    engine.set_live_lane(channel, true);
    engine.play();
    for &key in &keys {
        engine.note_on(channel, key, 0.8);
        let mut output = vec![0.0; (RATE as usize) * 2];
        engine.render(&mut output, 2);
        let left: Vec<f32> = output.chunks(2).map(|f| f[0]).collect();
        println!(
            "key {key}: f0={:?} rms={:.4} peak={:.3}",
            pitch(&left, 4410).map(|f| format!("{f:.2}")),
            rms(&left),
            left.iter().fold(0.0f32, |a, b| a.max(b.abs()))
        );
        engine.note_off(channel, key);
        let mut silence = vec![0.0; (RATE as usize / 2) * 2];
        engine.render(&mut silence, 2);
    }
}
