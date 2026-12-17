//! Play a real `.flm` project's DW Sampler channel with a real `.dwp` file standing in for its missing program,
//! exactly as the app's cache + sampler pipeline would.
//!
//! usage: flmplay <song.flm> <module-name> <dwp-file> <key> [key ...]

use std::path::PathBuf;
use std::sync::Arc;

use honeydew::flm;
use honeydew::flm::chunk::ContentPath;
use honeydew::sample_cache::{SampleCache, SampleKey};
use honeydew_audio::ProcessContext;
use honeydew_audio::dw_sampler::{DwSampler, DwZone};
use honeydew_audio::dwp::{Cstm, Zone};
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let song_path = &args[0];
    let name = &args[1];
    let dwp = &args[2];
    let keys: Vec<u8> = args[3..].iter().filter_map(|s| s.parse().ok()).collect();
    let bytes = std::fs::read(song_path).expect("read flm");
    let song = flm::read(&bytes).expect("flm");
    let (ci, module) = song
        .channels
        .iter()
        .enumerate()
        .find_map(|(ci, c)| {
            (c.rack.modules.iter())
                .find(|m| m.type_id == 1 && c.name == *name)
                .map(|m| (ci, m))
        })
        .map(|(ci, m)| (ci, m.clone()))
        .expect("a DW Sampler with that channel name");
    let cstm_blob = module.file.custom_data.clone().expect("CSTM");
    let cstm = Cstm::read(&cstm_blob);
    let program = cstm.program.as_ref().expect("a PATh");
    let program_path = {
        // `dw_path`'s encoding: u32 length + shorthand bytes.
        let raw = [&(program.path.len() as u32).to_le_bytes()[..], program.path].concat();
        let mut cursor = honeydew::flm::chunk::Cursor::new(&raw, "CSTM");
        cursor.content_path32().expect("path")
    };
    println!("channel {ci} {name:?}: PATh {program_path:?}, params {:?}", module.params);
    let file = ContentPath::Plain(dwp.clone());
    let dwp_bytes = std::fs::read(dwp).expect("read dwp");
    let read = {
        let (want, real, bytes) = (program_path.clone(), file.clone(), dwp_bytes.clone());
        move |p: &ContentPath| (*p == want || *p == real).then(|| bytes.clone())
    };
    let disk = {
        let (want, real, path) = (program_path.clone(), file.clone(), dwp.clone());
        Arc::new(move |p: &ContentPath| {
            (*p == want || *p == real).then(|| PathBuf::from(&path))
        }) as Arc<dyn Fn(&ContentPath) -> Option<PathBuf> + Send + Sync>
    };
    // Point the module's PATh at the real file for the load (the project's own file is not here).
    let mut patched = module.clone();
    let mut payload = (dwp.len() as u32).to_le_bytes().to_vec();
    payload.extend(dwp.as_bytes());
    let blob = [
        b"10WDPATh".as_slice(),
        &(payload.len() as u32).to_le_bytes(),
        &payload,
    ]
    .concat();
    patched.file.custom_data = Some(blob);
    let mut cache = SampleCache::default();
    cache.set_disk(Some(disk));
    cache.load_dw(&patched, &read);
    let program = cache.program(&file).expect("the program loads");
    let zones: Vec<DwZone> = program
        .iter()
        .filter_map(|(zone, key)| {
            let zone = match (cstm.program.as_ref().and_then(|p| p.root), key) {
                (Some(root), SampleKey::File(file2)) if *file2 == file => Zone { root, ..*zone },
                _ => *zone,
            };
            Some(DwZone {
                zone,
                sample: cache.pcm(key)?,
            })
        })
        .collect();
    println!("{} zones ({} disk)", zones.len(), zones.iter().filter(|z| matches!(z.sample, honeydew_audio::stream::Pcm::Disk(_))).count());
    let mut sampler = DwSampler::new(RATE, zones, cstm.midi);
    for (i, v) in module.params.iter().enumerate() {
        sampler.set_parameter(i, *v);
    }
    if let Some(rings) = sampler.rings() {
        cache.streamer().register(rings);
    }
    for &key in &keys {
        sampler.all_notes_off();
        sampler.note_on(key, 0.8, 0.5);
        let (left, right) = render(&mut sampler, (RATE as usize) * 2);
        let f0 = pitch(&left, 4410);
        println!(
            "key {key}: f0={:?} rms={:.4} peak={:.3}",
            f0.map(|f| format!("{f:.2}")),
            rms(&left),
            left.iter().chain(right.iter()).fold(0.0f32, |a, b| a.max(b.abs()))
        );
        sampler.note_off(key);
    }
}
