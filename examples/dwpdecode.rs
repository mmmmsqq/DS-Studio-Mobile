//! Decode a DirectWave program's zones and report which fail (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: dwpdecode <file.dwp>");
    let step: usize = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(1);
    let bytes = std::fs::read(&path).expect("read");
    let Some(zones) = honeydew_audio::dwp::read(&bytes) else {
        println!("not a .dwp");
        return;
    };
    let (mut ok, mut fail) = (0, 0);
    for (i, z) in zones.iter().enumerate() {
        if i % step != 0 { continue; }
        match z.decode() {
            Some(s) => { ok += 1; println!("#{i} keys={}-{} root={} frames={} rate={}", z.zone.key_low, z.zone.key_high, z.zone.root, s.frames(), s.sample_rate); }
            None => { fail += 1; println!("#{i} keys={}-{} root={} DECODE FAILED (declared {})", z.zone.key_low, z.zone.key_high, z.zone.root, z.declared_frames()); }
        }
    }
    println!("ok {ok} fail {fail}");
}
