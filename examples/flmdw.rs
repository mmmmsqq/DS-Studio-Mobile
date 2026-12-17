//! Print the DW Samplers of an `.flm` project: their `CSTM` program path, zones and params.

use honeydew::flm;
use honeydew::song::ChannelKind;
use honeydew_audio::dwp::Cstm;

fn main() {
    let path = std::env::args().nth(1).expect("usage: flmdw <song.flm>");
    let bytes = std::fs::read(&path).expect("read");
    let song = flm::read(&bytes).expect("flm");
    for (ci, channel) in song.channels.iter().enumerate() {
        for module in &channel.rack.modules {
            if module.type_id != 1 {
                continue;
            }
            let Some(blob) = module.file.custom_data.as_deref() else {
                continue;
            };
            let cstm = Cstm::read(blob);
            println!(
                "channel {ci} {:?} module {} params[3]={:?} midi={:?} all={:?}",
                channel.name,
                module.instance_id,
                module.params.get(3),
                cstm.midi,
                module.params
            );
            if let Some(program) = &cstm.program {
                println!(
                    "  PATh {:?} init={:?} root={:?}",
                    String::from_utf8_lossy(program.path),
                    program.init,
                    program.root
                );
            }
            for (i, (path, zone)) in cstm.zones.iter().enumerate() {
                println!(
                    "  ZONE {i} {:?} keys={}-{} root={} vel={}-{}",
                    String::from_utf8_lossy(path),
                    zone.key_low,
                    zone.key_high,
                    zone.root,
                    zone.vel_low,
                    zone.vel_high
                );
            }
            let mut notes = Vec::new();
            for lane in &channel.lanes {
                for clip in &lane.clips {
                    for event in &clip.events {
                        if let honeydew::song::Event::Note { key, velocity, len_beats, .. } = event {
                            notes.push((*key, *velocity, *len_beats));
                        }
                    }
                }
            }
            if !notes.is_empty() {
                let keys: Vec<u8> = notes.iter().map(|n| n.0).collect();
                println!(
                    "  {ci} {:?} notes {} keys {}..{} used {:?} vels {:?}",
                    channel.name,
                    notes.len(),
                    keys.iter().min().unwrap(),
                    keys.iter().max().unwrap(),
                    {
                        let mut u = keys.clone();
                        u.sort();
                        u.dedup();
                        u
                    }
                    ,
                    {
                        let mut v: Vec<u8> = notes.iter().map(|n| n.1).collect();
                        v.sort(); v.dedup(); v
                    }
                );
            }
            println!("  keys {}..{} minimized {}", module.file.key_low, module.file.key_high, module.minimized);
            println!("  kind {:?}", channel.kind);
            if matches!(channel.kind, ChannelKind::Synth(_)) {
                // The song's channel root (FL's C5 = 60 by default) is not stored here.
            }
        }
    }
}
