use std::env;
fn main() {
    let p = env::args().nth(1).expect("path");
    let bytes = std::fs::read(&p).unwrap();
    match honeydew_audio::instr::to_dwp(&bytes) {
        Some(dwp) => {
            let zones = honeydew_audio::dwp::read(&dwp).unwrap_or_default();
            println!("{} zones", zones.len());
            for z in zones {
                println!("  root={} keys={}-{} file={:?}", z.zone.root, z.zone.key_low, z.zone.key_high, z.file);
            }
        }
        None => println!("to_dwp failed"),
    }
}
