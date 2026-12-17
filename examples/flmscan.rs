//! Print a saved project's channels, lanes, notes and DW programs (a debugging aid).
//!
//! usage: flmscan <file.flm> [channel]

fn main() {
    let path = std::env::args().nth(1).expect("usage: flmscan <file.flm> [ch]");
    let bytes = std::fs::read(&path).expect("read");
    let song = honeydew::flm::read(&bytes).expect("flm");
    println!("channels {} tempo {}", song.channels.len(), song.tempo_bpm);
    let want = std::env::args().nth(2).and_then(|c| c.parse::<usize>().ok());
    for (ci, ch) in song.channels.iter().enumerate() {
        let notes: usize = ch
            .lanes
            .iter()
            .flat_map(|l| &l.clips)
            .flat_map(|c| &c.events)
            .filter(|e| matches!(e, honeydew::song::Event::Note { .. }))
            .count();
        println!(
            "ch {ci:2} {:?} kind {:?} lanes {} notes {} modules {} params {:?}",
            ch.name,
            ch.kind,
            ch.lanes.len(),
            notes,
            ch.rack.modules.len(),
            &ch.params.0[..ch.params.0.len().min(8)]
        );
        for (mi, m) in ch.rack.modules.iter().enumerate() {
            if m.type_id != 1 {
                continue;
            }
            let cstm = honeydew_audio::dwp::Cstm::read(m.file.custom_data.as_deref().unwrap_or(&[]));
            let program = cstm.program.as_ref().map(|p| {
                let raw = [&(p.path.len() as u32).to_le_bytes()[..], &p.path].concat();
                let mut cursor = honeydew::flm::chunk::Cursor::new(&raw, "CSTM");
                format!("{:?}", cursor.content_path32())
            });
            println!("   module {mi} dw program {program:?}");
        }
        if want != Some(ci) {
            continue;
        }
        for (li, lane) in ch.lanes.iter().enumerate() {
            for clip in &lane.clips {
                println!(
                    "  lane {li} clip {} start beat {:.3} len {:.3} loop {:.3} offset {:.3} events {}",
                    clip.id,
                    clip.start_tick as f64 / 128.0,
                    clip.visible_len_beats,
                    clip.loop_len_beats,
                    clip.offset_beats,
                    clip.events.len()
                );
                for e in &clip.events {
                    if let honeydew::song::Event::Note {
                        pos,
                        len_beats,
                        key,
                        velocity,
                        ..
                    } = e
                    {
                        let beat = clip.start_tick as f64 / 128.0 + *pos as f64 / 128.0;
                        println!(
                            "    note beat {beat:.3} sec {:.3} len {len_beats:.3} key {key} vel {velocity}",
                            beat * 60.0 / song.tempo_bpm
                        );
                    }
                }
            }
        }
    }
}
