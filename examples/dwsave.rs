//! Dump decoded `.dwp` zones to WAV files (a debugging aid).
//! usage: dwsave <file.dwp> <out_dir> <index> [index ...]

use std::io::Write;
use std::sync::Arc;

use honeydew_audio::stream::Pcm;

fn wav(left: &[f32], right: Option<&[f32]>, rate: u32) -> Vec<u8> {
    let channels = if right.is_some() { 2 } else { 1 };
    let bits = 16u16;
    let data_len = (left.len() * channels * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend(b"RIFF");
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend((channels as u16).to_le_bytes());
    out.extend(rate.to_le_bytes());
    out.extend((rate * channels as u32 * 2).to_le_bytes());
    out.extend((channels as u16 * 2).to_le_bytes());
    out.extend(bits.to_le_bytes());
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for i in 0..left.len() {
        out.extend(((left[i].clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        if let Some(right) = right {
            out.extend(((right[i].clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = &args[0];
    let out_dir = &args[1];
    let bytes = std::fs::read(path).expect("read");
    let zones = honeydew_audio::dwp::read(&bytes).expect("dwp");
    for arg in &args[2..] {
        let index: usize = arg.parse().expect("index");
        let sample = zones[index].decode().expect("decode");
        let pcm: Pcm = Arc::new(sample).into();
        let data = pcm.whole().expect("whole");
        let wav = wav(&data.left, data.right.as_deref(), data.sample_rate);
        let name = format!("{out_dir}/zone{index}.wav");
        let mut file = std::fs::File::create(&name).expect("create");
        file.write_all(&wav).expect("write");
        println!("{name}: {} frames {} Hz", data.frames(), data.sample_rate);
    }
}
