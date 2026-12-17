//! Render a long DWP note and report level dips (a debugging aid for loop gaps).
use std::sync::Arc;
use honeydew_audio::dwp;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use honeydew_audio::instrument::Instrument;
use honeydew_audio::stream::{Pcm, Streamed};
use honeydew_audio::ProcessContext;

fn main() {
    let path = std::env::args().nth(1).expect("usage: dwloop <file.dwp> <key>");
    let key: u8 = std::env::args().nth(2).and_then(|k| k.parse().ok()).expect("key");
    let stream = std::env::args().any(|a| a == "--stream");
    let bytes = std::fs::read(&path).expect("read");
    let zones = dwp::read(&bytes).expect("dwp");
    let zones: Vec<DwZone> = zones.iter().filter_map(|z| {
        let sample: Pcm = if stream {
            let source = z.source(&bytes, std::path::Path::new(&path))?;
            let starts = [z.zone.loop_start as usize, z.zone.loop_end as usize];
            Pcm::Disk(Arc::new(Streamed::new(source, &starts)?))
        } else { Arc::new(z.decode()?).into() };
        Some(DwZone { zone: z.zone, sample })
    }).collect();
    let rate = 44_100.0f32;
    let context = ProcessContext { sample_rate: rate, tempo_bpm: 120.0, start_beat: 0.0, playing: true };
    let mut dw = DwSampler::new(rate, zones, Default::default());
    dw.note_on(key, 1.0, 0.5);
    let total = 8 * 44_100;
    let mut left = vec![0.0; total];
    let mut right = vec![0.0; total];
    dw.process(&mut left, &mut right, context);
    let win = 2_205; // 50 ms
    let env: Vec<f32> = left.chunks(win).map(|c| (c.iter().map(|v| v*v).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let med = { let mut e = env.clone(); e.sort_by(|a,b| a.partial_cmp(b).unwrap()); e[e.len()/2] };
    let dips: Vec<usize> = (0..env.len()).filter(|&i| env[i] < med * 0.25).collect();
    println!("median {med:.4} windows {} dips {}", env.len(), dips.len());
    for i in dips.iter().take(10) { println!("  dip at {:.2}s rms {:.4}", *i as f32 * 0.05, env[*i]); }
}
