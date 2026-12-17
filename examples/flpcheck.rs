//! Import an FLP and print what the importer reports (a debugging aid).
use std::path::Path;

fn main() {
    let path = std::env::args().nth(1).expect("usage: flpcheck <file.flp>");
    let bytes = std::fs::read(&path).expect("read");
    let factory = honeydew::content::Factory::new(Vec::new());
    let t = std::time::Instant::now();
    match honeydew::flp::import::import(&bytes, &factory) {
        Ok(imported) => {
            println!("OK in {:?}", t.elapsed());
            println!("title: {:?}", imported.song.title);
            println!("tempo: {}", imported.song.tempo_bpm);
            println!("channels: {}", imported.song.channels.len());
            let mut kinds = std::collections::BTreeMap::new();
            for c in &imported.song.channels {
                *kinds.entry(format!("{:?}", c.kind)).or_insert(0) += 1;
            }
            println!("kinds: {kinds:?}");
            let with_sf2 = imported.song.channels.iter().filter(|c| {
                c.rack.modules.iter().any(|m| {
                    m.file.custom_data.as_deref()
                        .and_then(honeydew::flm::sf2d::Sf2d::read)
                        .is_some()
                })
            }).count();
            println!("channels with SF2D: {with_sf2}");
            for c in imported.song.channels.iter().filter(|c| c.name == "Gaster" || c.name.starts_with("SGM-V2.01")) {
                let sf2 = c.rack.modules.iter().find_map(|m| m.file.custom_data.as_deref().and_then(honeydew::flm::sf2d::Sf2d::read));
                println!("  {}: {:?} sf2={:?}", c.name, c.kind, sf2);
            }
            println!("samples: {}", imported.samples.len());
            for n in imported.notices.iter().take(20) { println!("notice: {n}"); }
            println!("notices total: {}", imported.notices.len());
        }
        Err(e) => println!("ERR: {e}"),
    }
    let _ = Path::new(&path);
}
