//! Print each channel's note keys in a saved project (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: flmnotes <file.flm>");
    let bytes = std::fs::read(&path).expect("read");
    let song = honeydew::flm::read(&bytes).expect("flm");
    for (ci, ch) in song.channels.iter().enumerate() {
        let mut keys = Vec::new();
        for lane in &ch.lanes {
            for clip in &lane.clips {
                for e in &clip.events {
                    if let honeydew::song::Event::Note { key, .. } = e {
                        keys.push(*key);
                    }
                }
            }
        }
        if keys.is_empty() { continue; }
        keys.sort();
        println!("ch{ci} {:?} notes {} min={} max={} first={:?}", ch.name, keys.len(), keys[0], keys[keys.len()-1], &keys[..keys.len().min(6)]);
    }
}
