//! Print a DirectWave program's zones (a debugging aid).
fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read");
        let Some(zones) = honeydew_audio::dwp::read(&bytes) else {
            println!("{path}: not a .dwp");
            continue;
        };
        println!("{path}: {} zones", zones.len());
        for (i, z) in zones.iter().enumerate() {
            let zz = &z.zone;
            println!(
                "  #{i} file={:?} embedded={} keys={}-{} root={} vel={}-{} loop={} {}-{} floats={:?}",
                z.file,
                z.embedded(),
                zz.key_low,
                zz.key_high,
                zz.root,
                zz.vel_low,
                zz.vel_high,
                zz.loop_mode,
                zz.loop_start,
                zz.loop_end,
                zz.floats
            );
        }
    }
}
