//! Dump one DWP zone's decoded left channel as raw f32 (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: dwpdump <file.dwp> <zone> <out.raw>");
    let zone: usize = std::env::args().nth(2).and_then(|z| z.parse().ok()).expect("zone");
    let out = std::env::args().nth(3).expect("out");
    let bytes = std::fs::read(&path).expect("read");
    let zones = honeydew_audio::dwp::read(&bytes).expect("dwp");
    let z = zones.get(zone).expect("zone");
    let s = z.decode().expect("decode");
    let mut raw = Vec::with_capacity(s.left.len() * 4);
    for v in s.left.iter() { raw.extend_from_slice(&v.to_le_bytes()); }
    std::fs::write(&out, raw).unwrap();
    println!("zone {zone} keys={}-{} rate={} frames={}", z.zone.key_low, z.zone.key_high, s.sample_rate, s.frames());
}
