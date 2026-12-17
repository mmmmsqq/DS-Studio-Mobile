//! Render one DWP key and write it, printing zone/loop facts (debugging aid).
use std::sync::Arc;
use honeydew_audio::dwp;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use honeydew_audio::instrument::Instrument;
use honeydew_audio::stream::Pcm;
use honeydew_audio::ProcessContext;

fn main() {
    let path = std::env::args().nth(1).expect("dwp");
    let key: u8 = std::env::args().nth(2).and_then(|k| k.parse().ok()).expect("key");
    let out = std::env::args().nth(3).unwrap_or("/tmp/dwkick.wav".into());
    let bytes = std::fs::read(&path).expect("read");
    let zones = dwp::read(&bytes).expect("dwp");
    let zones: Vec<DwZone> = zones.iter().filter_map(|z| {
        let sample: Pcm = Arc::new(z.decode()?).into();
        let mut zone = z.zone;
        if let Ok(end) = std::env::var("DW_LOOP_END") {
            if let Ok(end) = end.parse::<u32>() {
                zone.loop_end = end;
            }
        }
        Some(DwZone { zone, sample })
    }).collect();
    println!("zones {} key {key}", zones.len());
    if let Some(z) = zones.iter().find(|z| (z.zone.key_low..=z.zone.key_high).contains(&key)) {
        println!("zone loop_mode {} loop {}-{} frames {} rate {}", z.zone.loop_mode, z.zone.loop_start, z.zone.loop_end, z.sample.frames(), z.sample.sample_rate());
    }
    let rate = 44_100.0f32;
    let context = ProcessContext { sample_rate: rate, tempo_bpm: 120.0, start_beat: 0.0, playing: true };
    let mut dw = DwSampler::new(rate, zones, Default::default());
    dw.note_on(key, 1.0, 0.5);
    let secs: usize = std::env::args().nth(4).and_then(|s| s.parse().ok()).unwrap_or(8);
    let total = secs * 44_100usize;
    let mut left = vec![0.0f32; total];
    let mut right = vec![0.0f32; total];
    for (l, r) in left.chunks_mut(1024).zip(right.chunks_mut(1024)) {
        dw.process(l, r, context);
    }
    let peak = left.iter().fold(0.0f32, |a, &b| a.max(b.abs()));
    println!("peak {peak:.3}");
    let mut wav = Vec::with_capacity(44 + left.len() * 8);
    let data = (left.len() * 8) as u32;
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&3u16.to_le_bytes()); // float
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44_100u32.to_le_bytes());
    wav.extend_from_slice(&(44_100u32 * 8).to_le_bytes());
    wav.extend_from_slice(&8u16.to_le_bytes());
    wav.extend_from_slice(&32u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for (l, r) in left.iter().zip(right.iter()) {
        wav.extend_from_slice(&l.to_le_bytes());
        wav.extend_from_slice(&r.to_le_bytes());
    }
    std::fs::write(&out, wav).unwrap();
}
