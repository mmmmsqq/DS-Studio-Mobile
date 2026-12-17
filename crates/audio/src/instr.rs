//! FL Studio's `.instr` instruments: `INST` chunk containers of `SINF` sample records and their `SDAT` PCM.
//!
//! [`to_dwp`] rewrites one into a `.dwp` with embedded audio, so the loader reads it like any other program.

use crate::dwp::Zone;

/// The note a sample file name names: `Horns Legato（C2-3-12）1.wav` is C2.
fn root_of(name: &str) -> Option<u8> {
    let bytes = name.as_bytes();
    for (i, &c) in bytes.iter().enumerate() {
        let pc = match c.to_ascii_uppercase() {
            b'C' => 0,
            b'D' => 2,
            b'E' => 4,
            b'F' => 5,
            b'G' => 7,
            b'A' => 9,
            b'B' => 11,
            _ => continue,
        };
        // A sharp (`#` or FL's `s`) or a flat (`b`) right after the letter shifts the note.
        let accidental = match bytes.get(i + 1) {
            Some(b'#') | Some(b's') | Some(b'S') => 1,
            Some(b'b') => -1,
            _ => 0,
        };
        let octave_at = if accidental == 0 { i + 1 } else { i + 2 };
        let Some(&octave) = bytes.get(octave_at) else { continue };
        if !octave.is_ascii_digit() {
            continue;
        }
        // FL names middle C `C5`; a `.dwp` of a `C2` sample stores root 48, so octave 2 is 48.
        let value = i32::from(octave - b'0') + 2;
        return u8::try_from(pc + accidental + 12 * value).ok();
    }
    None
}

/// The zone's root note from an SINF record: the ninth field byte holds the note less 36, the way FL stores it
/// (`C1` is 36, `A2` is 45). This is the authoritative pitch — the file name's octave convention drifts, so it is
/// only a fallback.
fn sinf_root(info: &[u8]) -> Option<u8> {
    let n1 = usize::from(u16::from_le_bytes([*info.get(0)?, *info.get(1)?]));
    let mut p = 2 + n1 * 2;
    let n2 = usize::from(u16::from_le_bytes([*info.get(p)?, *info.get(p + 1)?]));
    p += 2 + n2 * 2;
    let b0 = *info.get(p + 9)?;
    u8::try_from(i32::from(b0) + 36).ok().filter(|r| *r <= 127)
}

/// The sample's fundamental, by harmonic product spectrum with a parabolic peak: naming is only as good as the
/// library's tuning, so the audio is measured.
fn fundamental(pcm: &[u8]) -> Option<f32> {
    let frames = pcm.len() / 4;
    if frames < 4096 {
        return None;
    }
    let skip = (frames / 8).min(2048);
    let count = 16384.min(frames - skip);
    let x: Vec<f32> = (0..count)
        .map(|i| {
            let at = (skip + i) * 4;
            f32::from(i16::from_le_bytes([pcm[at], pcm[at + 1]])) / 32768.0
        })
        .collect();
    let mean = x.iter().sum::<f32>() / count as f32;
    let x: Vec<f32> = x.iter().map(|v| v - mean).collect();
    let spec = {
        let n = count;
        let mut re: Vec<f32> = (0..n).map(|i| x[i] * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / n as f32).cos())).collect();
        let mut im = vec![0.0f32; n];
        // Naive DFT is too slow; use a radix-2 FFT.
        fn fft(re: &mut [f32], im: &mut [f32]) {
            let n = re.len();
            let mut j = 0;
            for i in 1..n {
                let mut bit = n >> 1;
                while j & bit != 0 {
                    j ^= bit;
                    bit >>= 1;
                }
                j |= bit;
                if i < j {
                    re.swap(i, j);
                    im.swap(i, j);
                }
            }
            let mut len = 2;
            while len <= n {
                let ang = -std::f32::consts::TAU / len as f32;
                for i in (0..n).step_by(len) {
                    for k in 0..len / 2 {
                        let (wr, wi) = ((ang * k as f32).cos(), (ang * k as f32).sin());
                        let ur = re[i + k];
                        let ui = im[i + k];
                        let vr = re[i + k + len / 2] * wr - im[i + k + len / 2] * wi;
                        let vi = re[i + k + len / 2] * wi + im[i + k + len / 2] * wr;
                        re[i + k] = ur + vr;
                        im[i + k] = ui + vi;
                        re[i + k + len / 2] = ur - vr;
                        im[i + k + len / 2] = ui - vi;
                    }
                }
                len <<= 1;
            }
        }
        fft(&mut re, &mut im);
        let half = n / 2;
        (0..half).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt()).collect::<Vec<f32>>()
    };
    let sr = 44_100.0f32;
    let bin = sr / count as f32;
    let score = |f: f32| {
        let mut s = 1.0f32;
        for k in 1..=5 {
            let idx = (f * k as f32 / bin).round() as usize;
            s *= spec.get(idx).copied().unwrap_or(0.0).max(1e-9).powf(0.25);
        }
        s
    };
    let mut best = (0.0f32, 0.0f32);
    let mut f = 35.0f32;
    while f < 1200.0 {
        let s = score(f);
        if s > best.0 {
            best = (s, f);
        }
        f *= 1.005;
    }
    (best.0 > 0.0).then_some(best.1)
}

/// Resample the stereo PCM so its measured pitch becomes `target_hz`, keeping its length in tune: the sample then
/// plays its named note at the zone's root, whatever the library's tuning.
fn tune(pcm: &[u8], target_hz: f32) -> Option<Vec<u8>> {
    let actual = fundamental(pcm)?;
    let ratio = actual / target_hz;
    if !(0.5..=2.0).contains(&ratio) || (ratio - 1.0).abs() < 1e-4 {
        return None;
    }
    let frames = pcm.len() / 4;
    let out_frames = ((frames as f64) * f64::from(ratio)) as usize;
    let mut out = Vec::with_capacity(out_frames * 4);
    for i in 0..out_frames {
        let src = i as f64 / f64::from(ratio);
        let a = (src as usize).min(frames - 1);
        let b = (a + 1).min(frames - 1);
        let t = (src - a as f64) as f32;
        for ch in 0..2 {
            let at = |idx: usize| {
                let o = idx * 4 + ch * 2;
                f32::from(i16::from_le_bytes([pcm[o], pcm[o + 1]])) / 32768.0
            };
            let v = at(a) * (1.0 - t) + at(b) * t;
            let s = (v.clamp(-1.0, 1.0) * 32767.0) as i16;
            out.extend_from_slice(&s.to_le_bytes());
        }
    }
    Some(out)
}

fn chunks(bytes: &[u8]) -> Option<impl Iterator<Item = (&[u8], &[u8])>> {
    let mut at = 8;
    core::iter::from_fn(move || {
        let id = bytes.get(at..at + 4)?;
        let len = u32::from_le_bytes(bytes.get(at + 4..at + 8)?.try_into().ok()?) as usize;
        let data = bytes.get(at + 8..at + 8 + len)?;
        at += 8 + len;
        Some((id, data))
    })
    .into()
}

fn utf16(data: &[u8]) -> Option<String> {
    let n = usize::from(u16::from_le_bytes(data.get(..2)?.try_into().ok()?));
    let text = data.get(2..2 + n * 2)?;
    let units: Vec<u16> = text
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// A `.dwp` carrying `bytes`' samples, or `None` when they are not an `INST` instrument.
pub fn to_dwp(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.starts_with(b"INST\r\n\x1a\n") {
        return None;
    }
    let record = |tag: u32, data: &[u8]| {
        [
            &tag.to_le_bytes()[..],
            &(data.len() as u64).to_le_bytes(),
            data,
        ]
        .concat()
    };
    let mut samples: Vec<(u8, String, Vec<u8>)> = Vec::new();
    let mut info: Option<&[u8]> = None;
    for (id, data) in chunks(bytes)? {
        match id {
            b"SINF" => info = Some(data),
            b"SDAT" => {
                let (Some(info), Some(pcm)) = (info.take(), Some(data)) else {
                    continue;
                };
                let name = utf16(info).unwrap_or_default();
                let named = sinf_root(info).or_else(|| root_of(&name)).unwrap_or(48);
                samples.push((named, name, pcm.to_vec()));
            }
            _ => {}
        }
    }
    if samples.is_empty() {
        return None;
    }
    // Each SINF already carries its zone's root, so the layout is just: keep the loudest take per note, sort, and
    // span the keyboard between neighbouring notes.
    let mut chosen: Vec<(u8, String, Vec<u8>, f32)> = Vec::new();
    for (root, name, pcm) in samples.into_iter() {
        // Its loudest take represents the key: a quiet layer would thin the sound out.
        let frames = (pcm.len() / 4).max(1);
        let rms: f32 = (0..frames)
            .step_by(64)
            .map(|i| {
                let at = i * 4;
                let v = f32::from(i16::from_le_bytes([pcm[at], pcm[at + 1]])) / 32768.0;
                v * v
            })
            .sum::<f32>()
            / (frames as f32 / 64.0).max(1.0);
        match chosen.iter_mut().find(|(r, _, _, _)| *r == root) {
            Some(slot) if rms <= slot.3 => {}
            Some(slot) => *slot = (root, name, pcm, rms),
            None => chosen.push((root, name, pcm, rms)),
        }
    }
    chosen.sort_by_key(|(root, _, _, _)| *root);
    let samples: Vec<(u8, String, Vec<u8>)> =
        chosen.into_iter().map(|(r, n, p, _)| (r, n, p)).collect();
    let roots: Vec<u8> = samples.iter().map(|(r, _, _)| *r).collect();
    // A single-pitch instrument (all names the same note) spans the keyboard from its root; a multi-sampled one
    // answers keys around each root.
    let single = samples.len() == 1;
    let mut program = Vec::new();
    for (index, (root, name, pcm)) in samples.into_iter().enumerate() {
        // The data is 16-bit stereo, channels interleaved.
        let frames = u32::try_from(pcm.len() / 4).ok()?;
        if frames == 0 {
            continue;
        }
        let (key_low, key_high) = if single {
            (0, 127)
        } else {
            let prev = roots.iter().take(index).copied().filter(|r| *r < root).max();
            let next = roots.iter().skip(index + 1).copied().filter(|r| *r > root).min();
            (
                prev.map_or(0, |p| u8::midpoint(p, root)),
                next.map_or(127, |n| u8::midpoint(root, n).saturating_sub(1)),
            )
        };
        {
                let zone = Zone {
                    root,
                    key_low,
                    key_high,
                    vel_low: 0,
                    vel_high: 127,
                    gain: 1.0,
                    pan: 0.0,
                    loop_mode: 0,
                    floats: [0.0, 0.5, 1.0, 0.25],
                    ..Zone::default()
                };
                let keys = [
                    &[
                        zone.root,
                        zone.key_low,
                        zone.key_high,
                        zone.vel_low,
                        zone.vel_high,
                        0,
                        0,
                        0,
                        0,
                    ][..],
                    &zone.gain.to_le_bytes(),
                    &zone.pan.to_le_bytes(),
                    &[0; 8],
                ]
                .concat();
                // Stereo, 16-bit. The loader halves an embedded PCM rate at 44 kHz and up, so it is stored doubled
                // to play the samples at their own 44.1 kHz.
                let format = [
                    &u64::from(frames).to_le_bytes()[..],
                    &2u32.to_le_bytes(),
                    &16u32.to_le_bytes(),
                    &88_200f32.to_le_bytes(),
                    &0i32.to_le_bytes(),
                    &0u32.to_le_bytes(),
                    &0u32.to_le_bytes(),
                    &[0; 8],
                ]
                .concat();
                let floats: Vec<u8> = zone.floats.iter().flat_map(|f| f.to_le_bytes()).collect();
                let zone_bytes = [
                    record(0x1F4, &keys),
                    record(0x1F6, name.as_bytes()),
                    record(0x1F7, &format),
                    record(0x1FD, &floats),
                    record(0x205, &pcm),
                ]
                .concat();
                program.extend(record(3, &zone_bytes));
            }
    }
    if program.is_empty() {
        return None;
    }
    program.extend(record(2, &[]));
    Some([&b"DwPr"[..], &38u32.to_le_bytes(), &record(1, &program)].concat())
}
