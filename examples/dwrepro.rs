//! Minimal host repro for the DW Sampler zone/pitch bug: load a `.dwp`, decode its zones, play keys and
//! measure the fundamental and how long the note sounds.
//!
//! usage: dwrepro <file.dwp> <key> [key ...]

use honeydew_audio::ProcessContext;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use std::sync::Arc;
use honeydew_audio::dwp::{self, Midi};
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

/// Fundamental from rising zero crossings over `x`, interpolated.
fn pitch(x: &[f32]) -> Option<f64> {
    let crossings: Vec<f64> = (1..x.len())
        .filter(|&n| x[n - 1] <= 0.0 && x[n] > 0.0)
        .map(|n| (n - 1) as f64 + f64::from(-x[n - 1] / (x[n] - x[n - 1])))
        .collect();
    if crossings.len() < 3 {
        return None;
    }
    Some(
        (crossings.len() - 1) as f64 * f64::from(RATE)
            / (crossings[crossings.len() - 1] - crossings[0]),
    )
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum::<f64>() / x.len() as f64).sqrt()
}

/// Last frame whose neighbourhood has any signal, in seconds.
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

fn main() {
    let path = std::env::args().nth(1).expect("usage: dwrepro <file.dwp> <key>...");
    let keys: Vec<u8> = std::env::args()
        .skip(2)
        .filter_map(|s| s.parse().ok())
        .collect();
    let bytes = std::fs::read(&path).expect("read");
    let Some(parsed) = dwp::read(&bytes) else {
        println!("not a .dwp");
        return;
    };
    println!("{}: {} zones", path, parsed.len());
    let zones: Vec<DwZone> = parsed
        .iter()
        .filter_map(|z| {
            let sample = z.decode()?;
            Some(DwZone {
                zone: z.zone,
                sample: Arc::new(sample).into(),
            })
        })
        .collect();
    println!("decoded {} zones", zones.len());

    // Each zone's own fundamental (first 1 s), to compare against what the sampler plays.
    for &key in &keys {
        if let Some(index) = (0..zones.len()).find(|&i| {
            let z = &zones[i].zone;
            z.key_low <= key && key <= z.key_high
        }) {
            let z = &zones[index].zone;
            let (left, _) = render(
                &mut DwSampler::new(
                    RATE,
                    vec![zones[index].clone()],
                    Midi::default(),
                ),
                44_100,
            );
            println!(
                "  key {key}: zone #{index} keys={}-{} root={} sample f0={:?} rms={:.4} secs={:.3}",
                z.key_low,
                z.key_high,
                z.root,
                pitch(&left[4410..]).map(|f| format!("{f:.2}")),
                rms(&left),
                sounding_seconds(&left)
            );
        }
    }

    for &key in &keys {
        let mut dw = DwSampler::new(RATE, zones.clone(), Midi::default());
        dw.note_on(key, 0.8, 0.5);
        let (left, right) = render(&mut dw, 44_100);
        let f0 = pitch(&left[4410..]);
        println!(
            "key {key}: f0={:?} rms={:.4} secs={:.3} peak={:.3}",
            f0.map(|f| format!("{f:.2}")),
            rms(&left),
            sounding_seconds(&left),
            left.iter().chain(right.iter()).fold(0.0f32, |a, b| a.max(b.abs()))
        );
    }
}
