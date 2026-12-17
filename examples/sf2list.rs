//! Print a SoundFont's patches in the selector's order (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: sf2list <file.sf2>");
    let bytes = std::fs::read(&path).expect("read");
    match honeydew::sf2::presets(&bytes) {
        Ok(ps) => {
            println!("patches {}", ps.len());
            for (i, p) in ps.iter().enumerate().take(8) {
                println!("  #{i} bank{} prog{} {}", p.bank, p.preset, p.name);
            }
            for i in [45usize, 48, 54] {
                if let Some(p) = ps.get(i) { println!("  #{i} {}", p.name); }
            }
            if let Some(i) = ps.iter().position(|p| p.name.contains("Pizzicato")) {
                println!("Pizzicato at #{i}");
            }
        }
        Err(e) => println!("ERR: {e}"),
    }
}
