//! Compare a DWP zone's decoded rate with its streamed source's (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: dwprate <file.dwp>");
    let bytes = std::fs::read(&path).expect("read");
    let zones = honeydew_audio::dwp::read(&bytes).expect("dwp");
    for (i, z) in zones.iter().enumerate().take(3) {
        let decoded = z.decode().map(|s| (s.sample_rate, s.frames()));
        let source = z.source(&bytes, std::path::Path::new(&path)).map(|s| (s.rate, s.frames));
        println!("#{i} keys={}-{} root={} decode={:?} source={:?}", z.zone.key_low, z.zone.key_high, z.zone.root, decoded, source);
    }
}
