//! Host repro through the app's sample-cache pipeline (a DW Sampler whose `PATh` names a `.dwp` on disk), then
//! the DW Sampler itself: play keys and measure the fundamental and how long the note sounds.
//!
//! usage: dwapp <file.dwp> <key> [key ...]

use std::path::PathBuf;
use std::sync::Arc;

use honeydew::flm::chunk::ContentPath;
use honeydew::sample_cache::{SampleCache, SampleKey};
use honeydew::song::{ChannelKind, Song, SynthKind};
use honeydew_audio::ProcessContext;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use honeydew_audio::dwp::{Cstm, Midi, Zone};
use honeydew_audio::instrument::Instrument;

const RATE: f32 = 44_100.0;

fn context() -> ProcessContext {
    ProcessContext {
        sample_rate: RATE,
        tempo_bpm: 120.0,
        start_beat: 0.0,
        playing: false,
    }
}

fn render(dw: &mut DwSampler, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    for (l, r) in left.chunks_mut(512).zip(right.chunks_mut(512)) {
        dw.process(l, r, context());
    }
    (left, right)
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
}

fn sounding_seconds(x: &[f32]) -> f64 {
    let window = 256;
    let mut last = 0;
    for start in (0..x.len()).step_by(window) {
        let end = (start + window).min(x.len());
        if rms(&x[start..end]) > 1e-4 {
            last = end;
        }
    }
    last as f64 / f64::from(RATE)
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

fn main() {
    let file = std::env::args().nth(1).expect("usage: dwapp <file.dwp> <key>...");
    let args: Vec<String> = std::env::args().skip(2).collect();
    let scan = args.iter().any(|a| a == "scan");
    let keys: Vec<u8> = if scan { (0..=127).collect() } else { args.iter().filter_map(|s| s.parse().ok()).collect() };
    let path = ContentPath::Plain(file.clone());
    let bytes = std::fs::read(&file).expect("read");
    let read = {
        let (path, bytes) = (path.clone(), bytes.clone());
        move |p: &ContentPath| (*p == path).then(|| bytes.clone())
    };
    let disk = {
        let (path, file) = (path.clone(), file.clone());
        Arc::new(move |p: &ContentPath| (*p == path).then(|| PathBuf::from(&file)))
            as Arc<dyn Fn(&ContentPath) -> Option<PathBuf> + Send + Sync>
    };
    let mut song = Song::default();
    song.add_channel(ChannelKind::Synth(SynthKind::DwSampler));
    let payload = {
        let mut payload = (file.len() as u32).to_le_bytes().to_vec();
        payload.extend(file.as_bytes());
        payload
    };
    let cstm_blob = [
        b"10WDPATh".as_slice(),
        &(payload.len() as u32).to_le_bytes(),
        &payload,
    ]
    .concat();
    song.channels[1].rack.modules[0].file.custom_data = Some(cstm_blob);
    let mut cache = match std::env::var("DW_MAX_MB").ok().and_then(|v| v.parse::<usize>().ok()) {
        Some(mb) => SampleCache::with_max_bytes(mb << 20),
        None => SampleCache::default(),
    };
    cache.set_disk(Some(disk));
    cache.load(&song, &read);
    let blob = song.channels[1].rack.modules[0].file.custom_data.clone();
    let cstm = Cstm::read(blob.as_deref().unwrap());
    let program = cache.program(&path).expect("the program loads");
    let root = cstm.program.as_ref().and_then(|p| p.root);
    let zones: Vec<DwZone> = program
        .iter()
        .filter_map(|(zone, key)| {
            let zone = match (root, key) {
                (Some(root), SampleKey::File(file)) if *file == path => Zone { root, ..*zone },
                _ => *zone,
            };
            Some(DwZone {
                zone,
                sample: cache.pcm(key)?,
            })
        })
        .collect();
    let disk_zones = zones
        .iter()
        .filter(|z| matches!(z.sample, honeydew_audio::stream::Pcm::Disk(_)))
        .count();
    println!(
        "{} zones ({} streamed from disk), program root {root:?}",
        zones.len(),
        disk_zones
    );
    for &key in &keys {
        let picked: Vec<_> = zones
            .iter()
            .enumerate()
            .filter(|(_, z)| z.zone.key_low <= key && key <= z.zone.key_high)
            .map(|(i, z)| (i, z.zone.root, z.zone.vel_low, z.zone.vel_high))
            .collect();
        println!(
            "key {key}: {} zones, first {:?}",
            picked.len(),
            picked.first()
        );
    }
    let mut sampler = DwSampler::new(RATE, zones, cstm.midi);
    if let Some(rings) = sampler.rings() {
        cache.streamer().register(rings);
    }
    for &key in &keys {
        sampler.all_notes_off();
        for _ in 0..((RATE as usize) / 2) {
            let (mut l, mut r) = ([0.0f32], [0.0f32]);
            sampler.process(&mut l, &mut r, context());
        }
        sampler.note_on(key, 0.8, 0.5);
        if scan {
            let frames = (RATE as usize) * 3 / 10;
            let (left, right) = render(&mut sampler, frames);
            let r = rms(&left);
            println!("key {key}: rms={r:.5} peak={:.3}", left.iter().chain(right.iter()).fold(0.0f32, |a, b| a.max(b.abs())));
            sampler.note_off(key);
            continue;
        }
        let (left, right) = render(&mut sampler, 44_100);
        let f0 = pitch(&left, 4410);
        println!(
            "key {key}: f0={:?} rms={:.4} secs={:.3} peak={:.3}",
            f0.map(|f| format!("{f:.2}")),
            rms(&left),
            sounding_seconds(&left),
            left.iter().chain(right.iter()).fold(0.0f32, |a, b| a.max(b.abs()))
        );
        sampler.note_off(key);
    }
    let _ = Midi::default();
}
