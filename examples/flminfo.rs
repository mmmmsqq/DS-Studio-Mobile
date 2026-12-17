//! Print a saved project's DW Sampler modules (a debugging aid).
fn main() {
    let path = std::env::args().nth(1).expect("usage: flminfo <file.flm>");
    let bytes = std::fs::read(&path).expect("read");
    let song = honeydew::flm::read(&bytes).expect("flm");
    println!("channels {}", song.channels.len());
    for (ci, ch) in song.channels.iter().enumerate() {
        for m in &ch.rack.modules {
            if m.type_id != 1 { continue; }
            let cstm = honeydew_audio::dwp::Cstm::read(m.file.custom_data.as_deref().unwrap_or(&[]));
            let program = cstm.program.as_ref().map(|p| String::from_utf8_lossy(p.path).into_owned());
            println!("ch {ci} {:?} program={:?} own_zones={} midi_pb={} attack={} params={:?}",
                ch.name, program, cstm.zones.len(), cstm.midi.pb_range, cstm.midi.attack_flag, m.params);
            if let Some(first) = cstm.zones.first() {
                let z = first.1;
                println!("   zone0 keys={}-{} root={} vel={}-{} loop={}", z.key_low, z.key_high, z.root, z.vel_low, z.vel_high, z.loop_mode);
            }
        }
    }
}
