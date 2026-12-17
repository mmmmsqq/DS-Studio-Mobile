//! Render a DWP note and report its fundamental by zero crossings (a debugging aid).
use std::sync::Arc;

use honeydew_audio::dwp;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use honeydew_audio::instrument::Instrument;
use honeydew_audio::stream::{Pcm, Streamed};
use honeydew_audio::ProcessContext;

fn main() {
    let path = std::env::args().nth(1).expect("usage: dwpitch <file.dwp> <key>...");
    let bytes = std::fs::read(&path).expect("read");
    let zones = dwp::read(&bytes).expect("dwp");
    let stream = std::env::args().any(|a| a == "--stream");
    let zones: Vec<DwZone> = zones
        .iter()
        .filter_map(|z| {
            let sample: Pcm = if stream {
                let source = z.source(&bytes, std::path::Path::new(&path))?;
                let starts = [z.zone.loop_start as usize, z.zone.loop_end as usize];
                Pcm::Disk(Arc::new(Streamed::new(source, &starts)?))
            } else {
                Arc::new(z.decode()?).into()
            };
            Some(DwZone { zone: z.zone, sample })
        })
        .collect();
    println!("zones {}", zones.len());
    let rate = 44_100.0f32;
    let context = ProcessContext { sample_rate: rate, tempo_bpm: 120.0, start_beat: 0.0, playing: true };
    for key in std::env::args().skip(2).filter_map(|k| k.parse::<u8>().ok()) {
        let mut dw = DwSampler::new(rate, zones.clone(), Default::default());
        dw.note_on(key, 1.0, 0.5);
        let frames = 48_000;
        let mut left = vec![0.0; frames];
        let mut right = vec![0.0; frames];
        dw.process(&mut left, &mut right, context);
        // Autocorrelation over 0.2..0.8 s: the lag (20 Hz..2 kHz) that repeats best.
        let slice = &left[9_600..38_400];
        let (lo, hi) = ((rate / 2_000.0) as usize, (rate / 20.0) as usize);
        let mut best = (0.0f64, lo);
        for lag in lo..hi {
            let n = slice.len() - lag;
            let sum: f64 = (0..n).map(|i| f64::from(slice[i]) * f64::from(slice[i + lag])).sum();
            if sum > best.0 {
                best = (sum, lag);
            }
        }
        let hz = rate / best.1 as f32;
        println!("key {key}: {hz:.2} Hz");
    }
}
