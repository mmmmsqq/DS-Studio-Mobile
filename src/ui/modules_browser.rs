//! The Modules side browser: the modules a rack can add, by section, with search. The rack opens it from `Add Module`
//! and from a card's `Insert above` / `Insert below` / `Replace`; the caller keeps a [`ModulesBrowser`] while it is
//! open and applies a pick with [`add_module`], a `Paste` of the clipboard's modules with [`crate::ui::rack::paste`].
//! `Rack Preset` and `Instrument` hand over to the rack preset list and the Instruments list, shown in the same panel
//! (`ui::views::preset_picker`), whose Back comes back here.
//!
//! The SYNTH section (`3x Osc` to `Transistor Bass`) is a section like the others: a pick adds an instrument module
//! with the registry defaults and a fresh id, from `Add Module` and from `Insert above` / `Insert below` / `Replace`,
//! like any module. But `Paste` puts instrument modules only into a channel whose primary lane is a notes lane, and
//! the picker follows the same rule: on any other channel (drums, audio, effect track, master) the list leaves out
//! `Instrument`, the SYNTH section and the plugin instruments, and on all but a drum channel the NOTE EFFECT section
//! too (issue #40). The caller says which with
//! `show`'s [`Takes`], from [`crate::ui::rack::takes`], whose instruments are the one predicate `Paste` and a rack
//! preset's load use too.
//!
//! The current row is the last pick of the session.
//!
//! `Paste` is always listed and enabled: the clipboard holds the modules a card's `Copy` or the rack's `Copy Rack` put
//! there, and what does not fit the channel is the caller's `Cannot paste module`.
//!
//! `Sort` orders the list ([`ModuleOrdering`]): the picker's own "Category" is the sections table; its menu offers
//! `A-Z` and `Category` (never `Top Level`), the current one highlighted. Each opening is in Category unless the stored
//! `ModuleBrowserOrdering` names an ordering ([`crate::settings::Settings::module_ordering`], set into
//! [`ModulesBrowser::sort`]); the caller stores a pick there at once. "Top Level"'s item types are the actions, the
//! instruments and the effects (note effects included), its per-type index the module type id, and it has no section
//! rows; A-Z leaves out the grouping flags and so sorts the actions in with the modules.
//!
//! The panel itself, `SidePanel`, is shared with the preset picker ([`crate::ui::preset_picker`]), its rows one under
//! the next or, for the SoundFont picker's patches, a [`Grid`] scrolled across ([`SidePanel::show_grid`]).

use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::text_edit::TextEditState;
use eframe::egui::{
    Align, Align2, Area, Color32, Context, Id, Key, LayerId, Order, Pos2, Rect, Sense, TextEdit,
    Ui, emath::TSTransform, pos2, vec2,
};

use crate::icons::{IconId, draw_icon};
use crate::keymap;
use crate::metrics::{FontSize, Metrics};
use crate::params::{self, Role};
use crate::song::{ModuleInstance, Rack, SynthKind};
use crate::theme::DISABLED_ALPHA;
use crate::ui::buttons::{close_x, outline_circle_button};
use crate::ui::picker_preview::{Audition, KEYS_H, KeyStrip, STRIP_H, SampleStrip};
use crate::ui::popup::{PopupItem, PopupResult};
use crate::ui::preset_picker::{modal, natural};
use crate::ui::search_bar::{self, Mark, RowLook, SearchBar};
use crate::ui::widgets::{shrink, truncated};
use crate::ui::{Finger, UiCtx, anim, fingers, focus, focus_lost, scroller};
use honeydew_audio::lemon;

use Entry::Module as M;
use SynthKind as S;

/// An entry of the list: the three actions, an instrument or an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Paste,
    RackPreset,
    /// The Instruments list, whose pick adds an instrument loaded with the preset.
    Instrument,
    /// The DS Studio folder: the installed DS Studio CLAP plugins (Gridline's), listed by section. Shown only when
    /// the app has such plugins installed.
    DsStudio,
    /// The AAP Plugin folder: the installed Android Audio Plugins (AAP), each a separate app. Shown only when
    /// the app has such plugins installed.
    Aap,
    /// The Open-Source Plugins folder: this build's ports of open-source plugins (DS Studio Mobile; the uids in
    /// `crate::plugins::builtin::open_source`), a flat list. Shown only when the app has one.
    OpenSource,
    /// An instrument module; addable only into a channel that takes instruments.
    Synth(SynthKind),
    /// An effect or note effect, by type id.
    Module(u16),
    /// An installed third-party plugin (desktop): an instrument is addable only into a channel that takes instruments.
    Plugin(PluginEntry),
}

/// An installed plugin as the list shows it ([`crate::plugins::available`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginEntry {
    /// `format:id`.
    pub uid: &'static str,
    /// Its name and format, `Name (VST3)`.
    pub name: &'static str,
    pub instrument: bool,
    /// The section inside the DS Studio folder (`ds-category:<name>` on the CLAP); "" elsewhere.
    pub category: &'static str,
}

impl Entry {
    /// The app's own entries of the list, not a plugin: `Paste`, the pickers and the two folders. Their names are the
    /// interface (and translated); a plugin's name is content and is drawn as written. A section's header is the
    /// app's grouping too (and translated; the `FILTER` header is 滤波器, a plugin called `Filter` stays `Filter`).
    fn is_host(self) -> bool {
        matches!(
            self,
            Self::Paste
                | Self::RackPreset
                | Self::Instrument
                | Self::DsStudio
                | Self::Aap
                | Self::OpenSource
        )
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Paste => "Paste",
            Self::RackPreset => "Rack Preset",
            Self::Instrument => "Instrument",
            Self::DsStudio => "DS Studio",
            Self::Aap => "AAP Plugin",
            Self::OpenSource => "Open-Source Plugins",
            Self::Synth(kind) => kind.label(),
            Self::Module(id) => params::module_spec(id).map_or("", |s| s.display_name),
            Self::Plugin(plugin) => plugin.name,
        }
    }
}

/// The sections of the installed plugins, after [`SECTIONS`]: instruments, then effects. DS Studio's own scanned
/// plugins (the Gridline packs, named `DS …`) are listed in the DS STUDIO section instead, with the built-in ones.
fn plugin_sections() -> [(&'static str, Vec<Entry>); 2] {
    use crate::song::plugin::intern;
    let (mut instruments, mut effects) = (Vec::new(), Vec::new());
    for plugin in crate::plugins::available() {
        // DS Studio's own: the "DS …" Gridline CLAP plugins and the AAP plugins are in the DS Studio folder.
        if plugin.name.starts_with("DS ") || plugin.format == "AAP" {
            continue;
        }
        let instrument = plugin.kind == crate::plugins::PluginKind::Instrument;
        let entry = Entry::Plugin(PluginEntry {
            uid: intern(&plugin.uid),
            name: intern(&format!("{} ({})", plugin.name, plugin.format)),
            instrument,
            category: "",
        });
        if instrument {
            &mut instruments
        } else {
            &mut effects
        }
        .push(entry);
    }
    [
        ("PLUGIN INSTRUMENTS", instruments),
        ("PLUGIN EFFECTS", effects),
    ]
}

/// A row of the list: a section header (upper case, on a darker band) or an entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    Section(&'static str),
    Item(Entry),
}

impl Row {
    /// The section label or the entry name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Section(label) => label,
            Self::Item(entry) => entry.name(),
        }
    }
}

/// The Modules sections: [`SECTIONS`], then Lemon Studio's built-in plugins ([`crate::plugins::builtin`]), on every
/// platform, in their own, LEMON STUDIO (#86): the instruments, then the effects, each by name.
fn sections() -> Vec<(Option<&'static str>, Vec<Entry>)> {
    let mut lemon: Vec<_> = (crate::plugins::builtin::all().iter())
        .map(|plugin| PluginEntry {
            uid: plugin.uid,
            name: plugin.name,
            instrument: plugin.instrument(),
            category: "",
        })
        .collect();
    lemon.sort_by(|a, b| (b.instrument.cmp(&a.instrument)).then_with(|| natural(a.name, b.name)));
    // DS Studio's own plugins — the built-in DS ones and the installed DS Studio CLAP plugins (Gridline's) — are in
    // the DS Studio folder (`Entry::DsStudio`), each under its function section; the outer list keeps LEMON STUDIO's
    // plugins only.
    let (_, lemon): (Vec<_>, Vec<_>) = lemon.into_iter().partition(|e| {
        e.name.starts_with("DS ")
            || crate::plugins::builtin::open_source(e.uid)
            || crate::plugins::builtin::open_source_named(e.name)
    });
    let lemon = (
        Some("LEMON STUDIO"),
        lemon.into_iter().map(Entry::Plugin).collect(),
    );
    (SECTIONS.iter())
        .map(|&(header, entries)| (header, entries.to_vec()))
        .chain([lemon])
        .collect()
}

/// The Modules sections, in order. The first group has no header. Ids by display name; where a name is shared
/// (Reverb, Limiter, Autoduck) the current, non-legacy id.
const SECTIONS: [(Option<&str>, &[Entry]); 7] = [
    (
        None,
        &[
            Entry::Paste,
            Entry::RackPreset,
            Entry::Instrument,
            Entry::DsStudio,
            Entry::Aap,
            Entry::OpenSource,
        ],
    ),
    (
        Some("SYNTH"),
        &[
            Entry::Synth(S::ThreeXOsc),
            Entry::Synth(S::DwSampler),
            Entry::Synth(S::GmSynth),
            Entry::Synth(S::MiniSynth),
            Entry::Synth(S::Slicer),
            Entry::Synth(S::SoundFontPlayer),
            Entry::Synth(S::SuperSaw),
            Entry::Synth(S::TransistorBass),
        ],
    ),
    (
        Some("ECHO"),
        &[M(32), M(35), M(lemon::REVERB), M(18), M(16)],
    ),
    (
        Some("LEVEL"),
        &[
            M(29),
            M(8),
            M(honeydew_audio::de_esser::DE_ESSER),
            M(honeydew_audio::denoise::DENOISE),
            M(6),
            M(27),
            M(20),
            M(28),
            M(lemon::LIMITER),
            M(36),
            M(41),
        ],
    ),
    (
        Some("FILTER"),
        &[
            M(40),
            M(honeydew_audio::dynamic_eq::DYNAMIC_EQ),
            M(3),
            M(9),
            M(7),
            M(34),
            M(44),
            M(15),
            M(30),
        ],
    ),
    (
        Some("MISC"),
        &[
            M(26),
            M(11),
            M(13),
            M(honeydew_audio::half_time::HALF_TIME),
            M(honeydew_audio::modulator::MODULATOR),
            M(4),
            M(14),
            M(25),
            M(45),
            M(42),
            M(46),
            M(24),
            M(43),
        ],
    ),
    (Some("NOTE EFFECT"), &[M(51), M(47), M(49), M(50), M(48)]),
];

/// The Modules picker's orderings, in creation order, each with its `ModuleBrowserOrdering` id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModuleOrdering {
    /// Every entry by its name, natural alphanumeric ([`natural`]).
    AZ = 1,
    /// By item type, then the per-type index ([`Entry::top_level`]), else alphanumeric. Never in this picker's menu.
    TopLevel = 2,
    /// The sections, each under its header row: the [`SECTIONS`] table. The picker's own.
    #[default]
    Category = 3,
}

impl ModuleOrdering {
    const ALL: [Self; 3] = [Self::AZ, Self::TopLevel, Self::Category];
    /// What `Sort`'s menu offers.
    const MENU: [Self; 2] = [Self::AZ, Self::Category];

    pub fn label(self) -> &'static str {
        match self {
            Self::AZ => "A-Z",
            Self::TopLevel => "Top Level",
            Self::Category => "Category",
        }
    }

    /// Its stored `ModuleBrowserOrdering`.
    pub fn id(self) -> i32 {
        self as i32
    }

    /// The ordering stored as `id`, if any.
    pub fn from_id(id: i32) -> Option<Self> {
        Self::ALL.into_iter().find(|o| o.id() == id)
    }
}

impl Entry {
    /// "Top Level"'s item type and per-type index: the actions, which have none, then the instruments, then the
    /// effects and note effects, each by module type id.
    fn top_level(self) -> (u8, u16) {
        match self {
            Self::Paste
            | Self::RackPreset
            | Self::Instrument
            | Self::DsStudio
            | Self::Aap
            | Self::OpenSource => (0, 0),
            Self::Synth(kind) => (1, kind.type_id()),
            Self::Module(id) => (2, id),
            Self::Plugin(plugin) => (if plugin.instrument { 1 } else { 2 }, u16::MAX),
        }
    }
}

/// What a channel's rack takes besides effects, each kind taking what the one before it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Takes {
    Effects,
    /// A drum channel's: its hits pass them (issue #40).
    NoteEffects,
    /// A notes channel's: instruments and note effects.
    Instruments,
}

/// The list for `query` in `sort`: the entries whose name contains it, ignoring case, and that the channel takes
/// (`takes`, [`Entry::fits`]). In `Category` each section header is kept while one of its entries is; the other
/// orderings have no section rows.
pub fn rows(query: &str, sort: ModuleOrdering, takes: Takes) -> Vec<Row> {
    rows_in(query, sort, takes, None)
}

/// The built-in DS plugins' function section in the DS Studio folder: the ones Gridline has no counterpart for.
fn ds_builtin_section(name: &str) -> &'static str {
    match name {
        "DS FET Comp" | "DS De-esser" | "DS Opto Comp" | "DS Multiband Dynamics" | "DS Sweetener" => "Dynamics",
        "DS Gate Reverb" | "DS Tape Echo" | "DS Vintage Reverb" | "DS Reverb 2" => "Delay & reverb",
        "DS Air EQ" | "DS Passive EQ" | "DS Dynamic EQ" => "Filter",
        "DS Retro Color" | "DS Thickener" => "Distortion",
        "DS Bus Comp 2" | "DS Master 10" | "DS Channel 4" | "DS Dynamics" => "Dynamics",
        "DS Vocal 3" => "Misc",
        "DS Pitch FX" => "Misc",
        "DS Pitch" => "Misc",
        "DS Time Shaper" => "Modulation",
        "DS Amp Guitar" | "DS Vinyl" => "Distortion",
        "DS Loudness Meter" => "Visual",
        _ => "Misc",
    }
}

/// The DS Studio folder's plugins: our own — the installed DS Studio CLAP plugins (the Gridline ones: vendor
/// "DS Studio", format CLAP, names `DS …`, each with its function section from the CLAP's `ds-category:` feature)
/// and the built-in DS plugins, each under its function section too.
fn ds_entries() -> Vec<Entry> {
    use crate::song::plugin::intern;
    let mut out: Vec<Entry> = (crate::plugins::available().into_iter())
        .filter(|p| p.format == "CLAP" && p.vendor == "DS Studio" && p.name.starts_with("DS "))
        .map(|p| {
            Entry::Plugin(PluginEntry {
                uid: intern(&p.uid),
                name: intern(&format!("{} ({})", p.name, p.format)),
                instrument: p.kind == crate::plugins::PluginKind::Instrument,
                category: intern(if p.category.is_empty() { "Misc" } else { p.category.as_str() }),
            })
        })
        .collect();
    for plugin in (crate::plugins::builtin::all().iter()).filter(|p| p.name.starts_with("DS ")) {
        out.push(Entry::Plugin(PluginEntry {
            uid: plugin.uid,
            name: plugin.name,
            instrument: plugin.instrument(),
            category: ds_builtin_section(plugin.name),
        }));
    }
    out.sort_by(|a, b| natural(a.name(), b.name()));
    out
}

/// The AAP Plugin folder's plugins: the installed Android Audio Plugins (AAP), each a separate app, as
/// `Name (AAP)`. The folder appears only when the app has some installed (it is not inside the DS Studio folder).
fn aap_entries() -> Vec<Entry> {
    use crate::song::plugin::intern;
    let mut out: Vec<Entry> = (crate::plugins::aap::available().into_iter())
        .map(|info| {
            Entry::Plugin(PluginEntry {
                uid: intern(&info.uid()),
                name: intern(&format!("{} (AAP)", info.name)),
                instrument: info.instrument,
                category: "",
            })
        })
        .collect();
    out.sort_by(|a, b| natural(a.name(), b.name()));
    out
}

/// The Open-Source Plugins folder's plugins: the built-in ports of open-source plugins, as `Name` (their uids are
/// in `crate::plugins::builtin::open_source`), a flat list.
fn open_source_entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = (crate::plugins::builtin::all().iter())
        .filter(|p| {
            crate::plugins::builtin::open_source(p.uid)
                || crate::plugins::builtin::open_source_named(p.name)
        })
        .map(|plugin| {
            Entry::Plugin(PluginEntry {
                uid: plugin.uid,
                name: plugin.name,
                instrument: plugin.instrument(),
                category: "",
            })
        })
        .collect();
    out.sort_by(|a, b| natural(a.name(), b.name()));
    out
}

/// Whether the app has any open-source plugin built in: then the Open-Source Plugins folder is listed.
fn has_open_source() -> bool {
    (crate::plugins::builtin::all().iter()).any(|p| {
        crate::plugins::builtin::open_source(p.uid)
            || crate::plugins::builtin::open_source_named(p.name)
    })
}

/// Whether the app has DS Studio plugins (the built-in DS ones, or installed DS Studio CLAP plugins): then the
/// DS Studio folder is listed.
pub(crate) fn has_ds_clap() -> bool {
    !ds_entries().is_empty()
}

/// Whether the app has AAP plugins installed: then the AAP Plugin folder is listed (below DS Studio).
fn has_aap_plugins() -> bool {
    !crate::plugins::aap::available().is_empty()
}

/// The order the DS Studio folder lists its sections in: instruments first, then effects, the common ones first.
const DS_SECTIONS: &[&str] = &[
    "Synth",
    "Drums",
    "Sampler",
    "MIDI",
    "Utility",
    "Dynamics",
    "Filter",
    "Distortion",
    "Delay & reverb",
    "Modulation",
    "Pitch",
    "Spectral",
    "Multi FX",
    "Routing",
    "Controller",
    "Visual",
    "Misc",
    "Imported",
];

fn ds_section_rank(name: &str) -> usize {
    DS_SECTIONS
        .iter()
        .position(|s| *s == name)
        .unwrap_or(DS_SECTIONS.len())
}

/// The folders the browser opens in place (its own title and Back, no sections of their own).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Folder {
    /// The DS Studio folder: its CLAP plugins, by section.
    DsStudio,
    /// The AAP Plugin folder: the installed AAP plugins, a flat list.
    Aap,
    /// The Open-Source Plugins folder: the built-in ports of open-source plugins, a flat list.
    OpenSource,
}

/// Like [`rows`], with `folder`: the list inside one of the browser's folders. Kept separate so `rows` keeps its
/// signature for the tests.
fn rows_in(query: &str, sort: ModuleOrdering, takes: Takes, folder: Option<Folder>) -> Vec<Row> {
    let query = query.to_lowercase();
    let hit = |e: &&Entry| e.fits(takes) && e.name().to_lowercase().contains(&query);
    if folder == Some(Folder::Aap) {
        // All of the app's AAP plugins, as a flat list (both instruments and effects).
        let mut entries: Vec<Entry> = aap_entries();
        entries.retain(|e| e.fits(takes) && e.name().to_lowercase().contains(&query));
        entries.sort_by(|a, b| natural(a.name(), b.name()));
        return entries.into_iter().map(Row::Item).collect();
    }
    if folder == Some(Folder::OpenSource) {
        let mut entries: Vec<Entry> = open_source_entries();
        entries.retain(|e| e.fits(takes) && e.name().to_lowercase().contains(&query));
        entries.sort_by(|a, b| natural(a.name(), b.name()));
        return entries.into_iter().map(Row::Item).collect();
    }
    if folder == Some(Folder::DsStudio) {
        let mut entries: Vec<Entry> = ds_entries();
        entries.retain(|e| e.fits(takes) && e.name().to_lowercase().contains(&query));
        if sort != ModuleOrdering::Category {
            entries.sort_by(|a, b| natural(a.name(), b.name()));
            return entries.into_iter().map(Row::Item).collect();
        }
        let mut groups: Vec<(&'static str, Vec<Entry>)> = Vec::new();
        for e in entries {
            let section = match e {
                Entry::Plugin(p) => p.category,
                _ => "",
            };
            match groups.iter_mut().find(|(name, _)| *name == section) {
                Some((_, list)) => list.push(e),
                None => groups.push((section, vec![e])),
            }
        }
        groups.sort_by_key(|(name, _)| ds_section_rank(name));
        let mut rows = Vec::new();
        for (name, entries) in groups {
            rows.push(Row::Section(name));
            rows.extend(entries.into_iter().map(Row::Item));
        }
        return rows;
    }
    let plugins = plugin_sections();
    let sections = sections();
    if sort != ModuleOrdering::Category {
        let entries = sections.iter().flat_map(|(_, entries)| entries.iter());
        let entries = entries.chain(plugins.iter().flat_map(|(_, entries)| entries.iter()));
        let mut entries: Vec<Entry> = entries.filter(hit).copied().collect();
        let key = |e: &Entry| match sort {
            ModuleOrdering::TopLevel => e.top_level(),
            _ => (0, 0),
        };
        entries.sort_by(|a, b| (key(a).cmp(&key(b))).then_with(|| natural(a.name(), b.name())));
        return entries.into_iter().map(Row::Item).collect();
    }
    let mut rows = Vec::new();
    let plugins = plugins
        .iter()
        .map(|(header, entries)| (Some(*header), &entries[..]));
    let sections = sections
        .iter()
        .map(|(header, entries)| (*header, &entries[..]));
    for (header, entries) in sections.chain(plugins) {
        let mut hits = entries.iter().filter(hit).map(|&e| Row::Item(e)).peekable();
        if let (Some(header), Some(_)) = (header, hits.peek()) {
            rows.push(Row::Section(header));
        }
        rows.extend(hits);
    }
    rows
}

/// Where a picked module goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertAt {
    /// `Add Module`: the end of the chain. A note effect goes after the note effects at the top instead, as note
    /// effects sit before the instrument.
    End,
    /// `Insert above` the module with this instance id; [`InsertAt::End`] if it is gone.
    Above(i32),
    /// `Insert below` the module with this instance id; [`InsertAt::End`] if it is gone.
    Below(i32),
    /// `Replace` the module with this instance id: it goes, and the pick takes its place. [`InsertAt::End`] if it is
    /// gone.
    Replace(i32),
}

/// Adds module `type_id` at `at`, with its registry defaults and a fresh instance id, which it returns.
pub fn add_module(rack: &mut Rack, type_id: u16, at: InsertAt) -> i32 {
    let next_to = match at {
        InsertAt::End => None,
        InsertAt::Above(id) => rack.index_of(id),
        InsertAt::Below(id) => rack.index_of(id).map(|i| i + 1),
        InsertAt::Replace(id) => {
            let index = rack.index_of(id);
            if let Some(i) = index {
                rack.modules.remove(i);
            }
            index
        }
    };
    let note = |id| params::module_spec(id).is_some_and(|s| s.role == Role::NoteEffect);
    let index = next_to.unwrap_or_else(|| {
        if note(type_id) {
            rack.modules.iter().take_while(|m| note(m.type_id)).count()
        } else {
            rack.modules.len()
        }
    });
    rack.insert(index, type_id)
}

/// Adds a module hosting plugin `uid` at `at`, where [`add_module`] would add a module, started on the channel with id
/// `channel_id` ([`crate::plugins::add`]); its instance id, or why the plugin did not start (the rack unchanged).
pub fn add_plugin(
    rack: &mut Rack,
    channel_id: i32,
    uid: &str,
    at: InsertAt,
) -> Result<i32, String> {
    let end = rack.modules.len();
    let (index, replaced) = match at {
        InsertAt::End => (end, None),
        InsertAt::Above(id) => (rack.index_of(id).unwrap_or(end), None),
        InsertAt::Below(id) => (rack.index_of(id).map_or(end, |i| i + 1), None),
        InsertAt::Replace(id) => (rack.index_of(id).unwrap_or(end), Some(id)),
    };
    let added = crate::plugins::add(rack, channel_id, uid, index)?;
    if let Some(id) = replaced {
        rack.remove(id);
    }
    Ok(added)
}

/// Adds a copy of `module` (a clipboard or rack preset module) at `at`, where [`add_module`] would add its type, with a
/// fresh instance id, which it returns. Everything else is copied: params, common params, `CSTM`, the card's minimized
/// state.
pub fn paste_module(rack: &mut Rack, module: &ModuleInstance, at: InsertAt) -> i32 {
    let instance_id = add_module(rack, module.type_id, at);
    let pasted = rack.get_mut(instance_id).expect("just added");
    *pasted = ModuleInstance {
        instance_id,
        ..module.clone()
    };
    instance_id
}

// Sizes in U. The width is 18 U, at most the screen's; a portrait screen's whole width
// ([`is_portrait`](crate::metrics::is_portrait)).
const WIDTH: f32 = 18.0;
/// The header: 2 U, a 1 px `text` line under it, the X 1.5 U wide 0.25 U from the right edge, the Back
/// arrow (icon 43) 1.5 U wide at the left.
const HEADER_H: f32 = 2.0;
const CLOSE_W: f32 = 1.5;
const CLOSE_RIGHT: f32 = 0.25;
const BACK_W: f32 = 1.5;
/// The name field's title line.
const CRUMB_H: f32 = 0.7;
/// The left column of round buttons, and the list right of it.
const COLUMN_W: f32 = 2.0;
const BUTTON_D: f32 = 1.5;
/// Between the header and the first button.
const BUTTON_GAP: f32 = 0.5;
/// Between one button and the next; the gap under the header stays [`BUTTON_GAP`].
const BUTTON_APART: f32 = 0.25;
/// The buttons' labels: 8 pt, shrunk to fit the button.
const BUTTON_LABEL_PT: u8 = 8;
/// Left padding of the title and the name field's text (a row's own is [`search_bar::paint_row`]'s).
const PAD_X: f32 = 0.5;
/// Icon size factor of the close X (as the transport's), and of the ≡ button's icon (as SONGS').
const CLOSE_ICON: f32 = 0.7;
const MENU_ICON: f32 = 0.6;
/// The longest name the name field takes, in characters (as SONGS').
const NAME_LIMIT: usize = 255;
/// The tail a too-long title keeps after its middle ellipsis.
const TAIL_K: usize = 5;
/// The tail a too-long breadcrumb keeps at most, as SONGS' (the nearest folders, and the bin's `30 days`, stay
/// readable): its ellipsis then settles near the middle.
const CRUMB_TAIL_K: usize = 40;
/// The Back arrow's icon size factor.
const BACK_ICON: f32 = 0.7;
/// `text` alpha of a section header's band (disabled rows: [`DISABLED_ALPHA`]).
const SECTION_ALPHA: f32 = 0.05;
/// Every row's name: folders and items alike, one size in every side browser (the folder rows' FontSize 4); a found
/// row with a path is the exception ([`search_bar::paint_row`]). A section header's label is FontSize 3.
const ROW_FONT: FontSize = FontSize::Pt18;
const SECTION_FONT: FontSize = FontSize::Pt12;
/// The patch grid (the SoundFont picker): [`GRID_ROWS`] rows to a column, a column [`GRID_COLUMN_W`] wide, a row
/// [`GRID_ROW_H`] high, filled down a column and on to the next. It never scrolls up and down: a panel too short for
/// the rows shrinks them instead.
const GRID_ROWS: usize = 13;
const GRID_COLUMN_W: f32 = 8.0;
const GRID_ROW_H: f32 = 2.4;
/// A grid cell's inset on every side (the name's and its highlight's), the strip the scrollbar takes along the list's
/// bottom, and the list's right margin, past the last column's edge.
const GRID_PAD: f32 = 0.2;
const GRID_MARGIN: f32 = 0.5;
/// The grid's scrollbar: its thickness and `text` alpha, and the finger's grab, as a browser list's (#111).
const GRID_BAR_W: f32 = 0.15;
const GRID_BAR_ALPHA: f32 = 0.5;
const GRID_GRAB: f32 = 1.5;
/// A section header's label inset from the row's left.
const SECTION_PAD: f32 = 0.25;
/// Row flash on pick: a tapped item row is lit with `text` at this alpha, fading out linearly over [`FLASH_S`]
/// seconds.
const FLASH_ALPHA: f32 = 0.6;
const FLASH_S: f64 = 0.3;

/// What the user did in the browser this frame. Either way the browser is done: drop it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserAction {
    /// The close X, a click outside the panel, or Escape.
    Close,
    /// An instrument, effect or note effect, by type id; add it with [`add_module`].
    Pick(u16),
    /// An installed plugin, by `format:id`; add it with [`add_plugin`].
    Plugin(&'static str),
    /// `Paste`: add the clipboard's modules with [`crate::ui::rack::paste`].
    Paste,
    /// `Rack Preset`: open the rack preset list in the browser's place.
    RackPreset,
    /// `Instrument`: open the Instruments list in the browser's place, for the same insert point.
    Instrument,
    /// `DS Studio`: open the folder of the installed DS Studio CLAP plugins, listed by section. The browser handles
    /// it itself (it never reaches the caller).
    DsStudio,
    /// `AAP Plugin`: open the folder of the installed Android Audio Plugins. The browser handles it itself (it never
    /// reaches the caller).
    Aap,
    /// `Open-Source Plugins`: open the folder of the built-in open-source ports. The browser handles it itself (it
    /// never reaches the caller).
    OpenSource,
}

impl Entry {
    /// What a click on the entry does.
    fn action(self) -> BrowserAction {
        match self {
            Self::Paste => BrowserAction::Paste,
            Self::RackPreset => BrowserAction::RackPreset,
            Self::Instrument => BrowserAction::Instrument,
            Self::DsStudio => BrowserAction::DsStudio,
            Self::Aap => BrowserAction::Aap,
            Self::OpenSource => BrowserAction::OpenSource,
            Self::Synth(kind) => BrowserAction::Pick(kind.type_id()),
            Self::Module(id) => BrowserAction::Pick(id),
            Self::Plugin(plugin) => BrowserAction::Plugin(plugin.uid),
        }
    }

    /// Whether the entry is listed for a channel that `takes` it: `Instrument` and the instruments only where an
    /// instrument goes, the note effects also on a drum channel.
    fn fits(self, takes: Takes) -> bool {
        let note = |id| params::module_spec(id).is_some_and(|s| s.role == Role::NoteEffect);
        match self {
            Self::Instrument | Self::Synth(_) => takes == Takes::Instruments,
            Self::Module(id) if note(id) => takes >= Takes::NoteEffects,
            Self::Plugin(plugin) if plugin.instrument => takes == Takes::Instruments,
            Self::DsStudio => has_ds_clap(),
            Self::Aap => has_aap_plugins(),
            Self::OpenSource => has_open_source(),
            Self::Module(_) | Self::Plugin(_) | Self::Paste | Self::RackPreset => true,
        }
    }
}

/// The open browser's state. Make a fresh one each time it opens.
#[derive(Default)]
pub struct ModulesBrowser {
    panel: SidePanel,
    /// The list's ordering: set it from `ModuleBrowserOrdering` as the browser opens.
    pub sort: ModuleOrdering,
    /// A pick from `Sort`'s menu, the active ordering included: take it and store it as `ModuleBrowserOrdering`.
    pub sort_picked: Option<ModuleOrdering>,
    /// `Sort`'s menu, open, centred on its button.
    sort_menu: Option<Pos2>,
    /// The last pick: the current row.
    picked: Option<Entry>,
    /// Inside a folder (DS Studio or AAP Plugin).
    folder: Option<Folder>,
}

impl ModulesBrowser {
    /// The browser coming back from a list shown in its place (`Instrument`, `Rack Preset`): no slide-in.
    pub fn in_place() -> Self {
        Self {
            panel: SidePanel::in_place(),
            ..Self::default()
        }
    }

    /// Shows the panel over everything else; call it every frame while it is open. `takes`: what the channel takes, so
    /// whether `Instrument`, the SYNTH and the NOTE EFFECT rows are listed. See `SidePanel::show` for how it is modal
    /// and takes Escape.
    pub fn show(&mut self, ctx: &Context, cx: &UiCtx, takes: Takes) -> Option<BrowserAction> {
        let id = Id::new("modules_browser");
        // Before the panel, which would take Escape: the menu takes it first.
        if let Some(at) = self.sort_menu {
            let menu = ModuleOrdering::MENU.map(|o| (o, o.label()));
            let result = sort_menu(ctx, cx, id, at, &menu, self.sort);
            self.sort_picked = result.selected.or(self.sort_picked);
            if let Some(sort) = result.selected.filter(|&s| s != self.sort) {
                // A sort is a list refresh, from the top.
                self.sort = sort;
                self.panel.refreshed();
                self.panel.scroll_y = 0.0;
            }
            if result.close {
                self.sort_menu = None;
            }
        }
        let chrome = Chrome {
            id,
            title: match self.folder {
                Some(Folder::DsStudio) => "DS Studio",
                Some(Folder::Aap) => "AAP Plugin",
                Some(Folder::OpenSource) => "Open-Source Plugins",
                None => "Modules",
            },
            back: self.folder.is_some(),
            buttons: &[SideButton::Search, SideButton::Plain("Sort", true)],
            popup: self.sort_menu.is_some(),
        };
        let (sort, picked, folder) = (self.sort, self.picked, self.folder);
        let click = self.panel.show(ctx, cx, &chrome, |query| {
            let row = |row: Row| PanelRow {
                name: row.name(),
                folder: matches!(
                    row,
                    Row::Item(Entry::DsStudio) | Row::Item(Entry::Aap) | Row::Item(Entry::OpenSource)
                ),
                sub: None,
                kind: match row {
                    Row::Section(_) => RowKind::Section,
                    Row::Item(entry) => RowKind::Enabled(entry),
                },
                picked: matches!(row, Row::Item(e) if Some(e) == picked),
                mark: None,
                // A module's name is the plugin's (it stays as written); a section's header is the app's grouping
                // (and translated: `FILTER` → 滤波器 while the plugin `Filter` stays `Filter`).
                raw: match row {
                    Row::Section(_) => false,
                    Row::Item(entry) => !entry.is_host(),
                },
            };
            rows_in(query, sort, takes, folder).into_iter().map(row).collect()
        })?;
        match click {
            PanelClick::Close => Some(BrowserAction::Close),
            PanelClick::Row(entry) => {
                // A folder opens in place: DS Studio (its CLAP plugins, by section) or AAP Plugin (the installed
                // AAP plugins).
                if entry == Entry::DsStudio || entry == Entry::Aap || entry == Entry::OpenSource {
                    self.folder = Some(if entry == Entry::DsStudio {
                        Folder::DsStudio
                    } else if entry == Entry::Aap {
                        Folder::Aap
                    } else {
                        Folder::OpenSource
                    });
                    self.picked = Some(entry);
                    self.panel.refreshed();
                    self.panel.scroll_y = 0.0;
                    return None;
                }
                let action = entry.action();
                if matches!(action, BrowserAction::Pick(_) | BrowserAction::Plugin(_)) {
                    self.picked = Some(entry);
                }
                Some(action)
            }
            // `Sort`, the one button the panel hands back.
            PanelClick::Button(i) => {
                self.sort_menu = Some(layout(ctx.content_rect(), 1.0, cx.m).button(i));
                None
            }
            // Back from a folder: the main list again.
            PanelClick::Back => {
                if self.folder.is_some() {
                    self.folder = None;
                    self.picked = None;
                    self.panel.refreshed();
                    self.panel.scroll_y = 0.0;
                }
                None
            }
            // The browser asks for no name, has no folders and no select mode.
            PanelClick::Enter | PanelClick::Context(..) | PanelClick::Drag(_) => None,
        }
    }
}

/// `Sort`'s menu of the panel `id`, centred on `at`: one row per ordering, the `current` one highlighted.
pub(crate) fn sort_menu<T: Copy + PartialEq>(
    ctx: &Context,
    cx: &UiCtx,
    id: Id,
    at: Pos2,
    orderings: &[(T, &'static str)],
    current: T,
) -> PopupResult<T> {
    let items: Vec<_> = (orderings.iter().enumerate())
        .map(|(row, &(sort, label))| PopupItem {
            current: sort == current,
            ..PopupItem::new(sort, 0, row, label)
        })
        .collect();
    modal(ctx, cx, id.with("sort menu"), at, &items)
}

// ---- the side browser panel, which the preset picker shares ----

/// A round button down the panel's left edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SideButton<'a> {
    /// `Search`: toggles the search bar ([`SearchBar`]), which hands its query to the rows. The panel handles it.
    Search,
    /// Any other: its label, and whether it is enabled (else dimmed and inert). A click is the caller's.
    Plain(&'a str, bool),
    /// [`Self::Plain`] that is lit (a filled circle, as an open search's) while on: its label, whether it is on, and
    /// whether it is enabled (`Select`). One lit is select mode: Escape, `startSearch` and the search bar's hiding
    /// leave it with a [`PanelClick::Button`] for it, as a tap would.
    Toggle(&'a str, bool, bool),
    /// The ≡ options button (icon 27), enabled or not. Its id is `options`.
    Menu(bool),
}

/// The panel around its rows.
pub(crate) struct Chrome<'a> {
    pub id: Id,
    /// The header's text, top-left in large text: the root's title, or inside a folder its [`crumb_text`].
    pub title: &'a str,
    /// Inside a folder, or in a list shown in another's place: the Back arrow shows at the header's left, and Back,
    /// Ctrl+Up (`leaveFolder`) give [`PanelClick::Back`]. Otherwise it is hidden.
    pub back: bool,
    /// Down the left edge, in order.
    pub buttons: &'a [SideButton<'a>],
    /// A popup of the caller's is open over the panel (its ≡ menu, a message): it has the keyboard, so `startSearch`
    /// waits.
    pub popup: bool,
}

/// The header's text inside a folder: the breadcrumb path joined with " | ", after 5 leading spaces (room for the
/// Back arrow).
pub(crate) fn crumb_text<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let parts: Vec<&str> = parts.into_iter().collect();
    format!("     {}", parts.join(" | "))
}

/// How a row looks, and what a click on it gives.
pub(crate) enum RowKind<T> {
    /// A section header on a `text` α 0.05 band; inert.
    Section,
    /// A click gives this.
    Enabled(T),
    /// [`Self::Enabled`], selected in select mode: its checkbox has the inner disc.
    Selected(T),
    /// Dimmed and inert.
    Disabled,
}

/// A row of the list.
pub(crate) struct PanelRow<'a, T> {
    pub name: &'a str,
    /// A folder: a tap opens it, which is its own feedback, so it never flashes.
    pub folder: bool,
    /// A search result's folder path, under the name ([`search_bar::paint_row`]).
    pub sub: Option<&'a str>,
    pub kind: RowKind<T>,
    /// The current row: the last pick, or the folder holding it, drawn inverted outside select mode. The audition strip
    /// sits over a picked item row while it is on, and its loading pulse (a `text` fill under `menuFill` text) over a
    /// plain one: a picked row is not inverted while it loads.
    pub picked: bool,
    /// Its mark at the right end (the pickers' folders and files).
    pub mark: Option<Mark<'a>>,
    /// Content, not the app's interface: a plugin's name, a folder's, a preset's or a sample's. Drawn untranslated
    /// ([`crate::i18n::untranslated`]).
    pub raw: bool,
}

/// What the user clicked in the panel this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PanelClick<T> {
    /// The close X, a click outside the panel, or Escape.
    Close,
    /// The left button at this index (never `Search`); also the lit [`SideButton::Toggle`] that select mode leaves.
    Button(usize),
    /// An enabled row; also the picked row a second finger re-picks through the audition strip.
    Row(T),
    /// A secondary tap (right click) on an enabled row, where the panel offers select mode (an enabled
    /// [`SideButton::Toggle`]): the caller enters select mode, selects the row and opens its ≡ menu at this point.
    Context(T, Pos2),
    /// Enter in the name field [`SidePanel::ask`] opened: take the name with [`SidePanel::take_prompt`].
    Enter,
    /// Back up one folder: the header's Back arrow, or `leaveFolder` (Ctrl+Up, Cmd+Up on a Mac), shown inside a
    /// folder only ([`Chrome::back`]).
    Back,
    /// A long press then a drag on an item row: the caller may drag it out ([`crate::ui::file_drag`]).
    Drag(T),
}

/// The shape of a panel's grid ([`SidePanel::show_grid`]), in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Grid {
    /// Rows in a column: the next row past them starts the column to the right.
    pub rows: usize,
    /// A column's width, and the distance one column starts past the one before it.
    pub column_w: f32,
    /// A row's height; a panel too short for the rows shrinks them rather than cut them off.
    pub row_h: f32,
}

impl Grid {
    /// The SoundFont picker's patch grid: [`GRID_ROWS`] rows, [`GRID_COLUMN_W`] wide, [`GRID_ROW_H`] high.
    pub(crate) fn patches(m: &Metrics) -> Self {
        Self {
            rows: GRID_ROWS,
            column_w: m.u(GRID_COLUMN_W),
            row_h: m.u(GRID_ROW_H),
        }
    }
}

/// How the panel lays its rows out below the search bar.
enum List {
    /// One under the next, scrolled up and down.
    Rows,
    /// [`Grid`] rows to a column, the columns scrolled across ([`GRID_ROWS`] a column for the patches).
    Grid(Grid),
}

/// The open panel's state: the search, the scroll, the slide-in. Make a fresh one each time it opens: every opening
/// starts with the search reset and the keyboard focus moved into the browser.
#[derive(Default)]
pub(crate) struct SidePanel {
    search: SearchBar,
    /// It has drawn: the focus went into its list.
    opened: bool,
    /// The audition strip was on last frame: it took the focus as it came on.
    pub auditioned: bool,
    /// How far the list is scrolled up, in points.
    pub scroll_y: f32,
    /// How far a grid's columns are scrolled across, in points: the patch picker's. A panel uses one of this and
    /// `scroll_y`.
    pub scroll_x: f32,
    /// It takes another panel's place, already in place: no slide-in.
    in_place: bool,
    /// The next frame scrolls the picked row just into view, once.
    pub reveal: bool,
    /// The name field, while the caller asks for a name.
    prompt: Option<Prompt>,
    /// The audition strip over the picked row (instrument presets).
    pub audition: Audition,
    /// The sample strip at the bottom (sample pickers), once a sample is picked.
    pub sample: Option<SampleStrip>,
    /// The keys at the bottom (an instrument's presets, #98).
    pub keys: Option<KeyStrip>,
    /// Row flash on pick: the item row last tapped, by index and name (a list read again may move another row to that
    /// index: the flash then shows on none), and when (input time, in seconds), while its flash runs.
    flash: Option<(usize, String, f64)>,
}

/// The name field over the list ([`SidePanel::ask`]).
struct Prompt {
    title: &'static str,
    text: String,
    /// Just opened: the field takes the keyboard focus, its cursor at the end.
    focus: bool,
}

/// Where the parts of the panel go on `screen`, at slide-in position `p` (0 = just off the left edge, 1 = in place):
/// the panel is drawn at x + (p − 1)·W.
pub(crate) struct Layout {
    pub panel: Rect,
    pub header: Rect,
    pub close: Pos2,
    /// The Back arrow's touch area, inside a folder.
    pub back: Rect,
    /// Below the header, right of the button column. An open search bar moves its top down 1.75 U.
    pub list: Rect,
    /// The centre of the first left button.
    first_button: Pos2,
    button_step: f32,
}

impl Layout {
    /// The centre of the left button at `i`.
    pub fn button(&self, i: usize) -> Pos2 {
        self.first_button + vec2(0.0, i as f32 * self.button_step)
    }
}

pub(crate) fn layout(screen: Rect, p: f32, m: &Metrics) -> Layout {
    let w = match crate::metrics::is_portrait(screen) {
        true => screen.width(),
        false => m.u(WIDTH).min(screen.width()),
    };
    let w = m.round_px(w);
    let left = m.round_px(screen.left() + (p - 1.0) * w);
    let panel = Rect::from_min_size(pos2(left, screen.top()), vec2(w, screen.height()));
    let header = panel.with_max_y(panel.top() + m.u(HEADER_H));
    Layout {
        panel,
        header,
        close: pos2(
            panel.right() - m.u(CLOSE_RIGHT + CLOSE_W / 2.0),
            header.center().y,
        ),
        back: header.with_max_x(left + m.u(BACK_W)),
        list: Rect::from_min_max(pos2(left + m.u(COLUMN_W), header.bottom()), panel.max),
        first_button: pos2(
            left + m.u(COLUMN_W) / 2.0,
            header.bottom() + m.u(BUTTON_GAP + BUTTON_D / 2.0),
        ),
        button_step: m.u(BUTTON_D + BUTTON_APART),
    }
}

impl SidePanel {
    /// Asks for a name in a field over the list (`Create folder`, `Rename`), under the small `title`, starting with
    /// `text`. Enter gives [`PanelClick::Enter`], and [`Self::take_prompt`] the name; Escape or a click elsewhere
    /// drops it, and the panel stays open.
    pub(crate) fn ask(&mut self, title: &'static str, text: String) {
        self.prompt = Some(Prompt {
            title,
            text,
            focus: true,
        });
    }

    /// The search query; empty while the bar is hidden.
    pub(crate) fn query(&self) -> &str {
        self.search.query()
    }

    /// The name [`Self::ask`] asked for, once Enter gave [`PanelClick::Enter`]; it closes the field.
    pub(crate) fn take_prompt(&mut self) -> Option<String> {
        self.prompt.take().map(|p| p.text)
    }

    /// A panel that takes another's place on screen, already in place: no slide-in (the SoundFont picker's patches).
    pub(crate) fn in_place() -> Self {
        Self {
            in_place: true,
            ..Self::default()
        }
    }

    /// Shows the panel over everything else; call it every frame while it is open. `rows` gives the list for the
    /// search query (empty while the bar is hidden: the normal folder listing). The panel is modal: a click outside it
    /// (primary, secondary or middle) closes it and never reaches the widgets underneath.
    ///
    /// The browser below the header (its buttons, search bar and list) is focus container `id.with("browser")`, its list
    /// `id.with("rows")`, where the focus goes as the panel opens. `startSearch` (Ctrl+F) shows the search bar while the
    /// focus is inside the browser.
    ///
    /// Escape: this consumes it, and acts in order: it drops an open name field, else hides the search bar,
    /// else leaves select mode, else closes. In the app the panel is an overlay above the rack, and the app hands Escape to
    /// the topmost overlay only (`views::take_escape`, `Slots::overlays`), so one press closes the panel and the
    /// rack under it never sees it. A caller outside that mechanism must call this before any other consumer of
    /// Escape in the frame, or that consumer takes the key and the panel stays open. The backdrop that blocks
    /// the clicks sits at `Order::Middle`, so everything it must cover (the rack and its screens) has to live
    /// below `Order::Middle`; a layer at or above it is not blocked.
    pub fn show<'r, T: Copy>(
        &mut self,
        ctx: &Context,
        cx: &UiCtx,
        chrome: &Chrome,
        rows: impl FnOnce(&str) -> Vec<PanelRow<'r, T>>,
    ) -> Option<PanelClick<T>> {
        self.show_list(ctx, cx, chrome, List::Rows, rows)
    }

    /// [`Self::show`] with its rows in a [`Grid`] instead of a list: `grid` rows to a column, filled down a column
    /// and on to the next, the columns drawn left to right. Columns past the panel's right edge are scrolled into
    /// view sideways (a drag or the wheel), a thin bar along the list's bottom showing where in them the panel is;
    /// nothing scrolls up and down, and a panel too short for the rows shrinks them. The panel is [`Self::show`]'s
    /// otherwise: the header, the buttons, the search bar, the keys and Escape.
    pub(crate) fn show_grid<'r, T: Copy>(
        &mut self,
        ctx: &Context,
        cx: &UiCtx,
        chrome: &Chrome,
        grid: Grid,
        rows: impl FnOnce(&str) -> Vec<PanelRow<'r, T>>,
    ) -> Option<PanelClick<T>> {
        self.show_list(ctx, cx, chrome, List::Grid(grid), rows)
    }

    /// [`Self::show`] and [`Self::show_grid`], as `mode` lays the rows out.
    fn show_list<'r, T: Copy>(
        &mut self,
        ctx: &Context,
        cx: &UiCtx,
        chrome: &Chrome,
        mode: List,
        rows: impl FnOnce(&str) -> Vec<PanelRow<'r, T>>,
    ) -> Option<PanelClick<T>> {
        let (c, m) = (&cx.theme.colors, cx.m);
        let (text, ink) = (c.text.to_color32(), c.background.to_color32());
        let screen = ctx.content_rect();
        let id = chrome.id;
        // The slide-in: p ← (p + 1)/2 a drawn frame, the screen dimmed to α 0.6·p. The panel's touch areas move with it
        // (egui's widgets are where they are painted).
        let p = match self.in_place {
            true => 1.0,
            false => anim::browser_slide(anim::elapsed(ctx, id)),
        };
        if p < 1.0 {
            ctx.request_repaint();
        }
        // Laid out at rest: the touch handlers never check the animation. Only the drawing slides (below).
        let at = layout(screen, 1.0, m);
        let dx = layout(screen, p, m).panel.left() - at.panel.left();
        // The dim, straight into the backdrop's layer: egui shows it even in the frame it first lays the area out.
        ctx.layer_painter(LayerId::new(Order::Middle, id.with("backdrop")))
            .rect_filled(screen, 0.0, anim::dim(ink, anim::DIM_ALPHA * p));

        // The popup's backdrop (popup.rs): below the panel, above the screens.
        let backdrop = crate::ui::backdrop(ctx, id);
        let (browser_id, rows_id, field) = (id.with("browser"), id.with("rows"), id.with("query"));
        if !std::mem::replace(&mut self.opened, true) {
            focus::enter(ctx, rows_id);
        }
        // After a pick that turned the audition strip on, the focus sits on the strip, outside the browser.
        let strip_id = id.with("audition");
        if self.audition.on && !std::mem::replace(&mut self.auditioned, true) {
            focus::move_to(ctx, strip_id);
        }
        self.auditioned &= self.audition.on;
        // Select mode, as a tap on its lit toggle leaves it; a secondary tap enters it where it is offered.
        let selecting = (chrome.buttons.iter())
            .position(|b| matches!(b, SideButton::Toggle(_, true, _)))
            .map(PanelClick::Button);
        let selectable =
            (chrome.buttons.iter()).any(|b| matches!(b, SideButton::Toggle(_, _, true)));
        // The checkboxes grow in as select mode starts.
        let checks = selecting.map(|_| anim::browser_slide(anim::elapsed(ctx, id.with("select"))));
        let outside =
            backdrop.clicked() || backdrop.secondary_clicked() || backdrop.middle_clicked();
        let mut click = outside.then_some(PanelClick::Close);
        // Escape drops an open name field first, then hides the search bar (leaving select mode, the focus on
        // `Search`), else leaves select mode, else closes.
        if crate::ui::close_pressed(ctx) && self.prompt.take().is_none() {
            if self.search.shown() {
                self.search.end();
                self.refreshed();
                focus::move_to(ctx, id.with("search"));
                click = click.or(selecting);
            } else {
                click = click.or(selecting).or(Some(PanelClick::Close));
            }
        }
        let search = chrome.buttons.contains(&SideButton::Search);
        let free = self.prompt.is_none() && !chrome.popup;
        if search && free && self.search.start_key(ctx, browser_id, field) {
            self.refreshed();
            click = click.or(selecting);
        }
        // The keys a text field would take are its own.
        let keys = keymap::for_os(ctx.os());
        let typing = ctx.wants_keyboard_input();
        if chrome.back && !typing && ctx.input_mut(|i| keys.consume_press(i, "leaveFolder")) {
            click = click.or(Some(PanelClick::Back));
        }

        Area::new(id)
            .order(Order::Foreground)
            .fixed_pos(at.panel.min)
            .constrain(false)
            .fade_in(false)
            .show(ctx, |ui| {
                // The whole panel, so it swallows the clicks that hit no control.
                ui.allocate_exact_size(at.panel.size(), Sense::hover());
                let painter = ui.painter().clone();
                painter.rect_filled(at.panel, 0.0, c.menu_fill.to_color32());
                // The header's text runs up to the close X: the title at the root, the breadcrumb in a folder (its
                // leading spaces clear the Back arrow).
                let close_left = at.close.x - m.u(CLOSE_W / 2.0);
                let title = Rect::from_x_y_ranges(
                    at.panel.left() + m.u(PAD_X)..=close_left - m.u(PAD_X),
                    at.header.y_range(),
                );
                let (font, left) = (m.font_id(FontSize::Pt18), Align2::LEFT_CENTER);
                let tail = if chrome.back { CRUMB_TAIL_K } else { TAIL_K };
                truncated(&painter, title, left, chrome.title, font, text, tail);
                let px = 1.0 / m.ppp();
                let line = at.header.with_min_y(at.header.bottom() - px);
                painter.rect_filled(line, 0.0, text);
                // The shared close X on the panel's `menuFill`.
                let cell = Rect::from_center_size(at.close, vec2(m.u(CLOSE_W), m.u(CLOSE_W)));
                let surface = (c.menu_fill.to_color32(), 0.5);
                let close = close_x(ui, cx, id.with("close"), cell, surface, CLOSE_ICON);
                if close.clicked() {
                    click = Some(PanelClick::Close);
                }
                if chrome.back {
                    // The whole header up to the close X goes back a folder, as FLM's does: the arrow is only the
                    // visible cue, and its own square is too small a target to hit.
                    let back = ui.interact(title, id.with("back"), Sense::click());
                    draw_icon(&painter, at.back, IconId::Previous, text, BACK_ICON, m);
                    if back.clicked() {
                        click = Some(PanelClick::Back);
                    }
                }

                // The browser: the left buttons, the search bar and the list.
                let browser = at.panel.with_min_y(at.header.bottom());
                focus::open(ui, browser_id, browser);
                // Search toggles the bar; the others are the caller's.
                let d = m.u(BUTTON_D);
                for (i, &button) in chrome.buttons.iter().enumerate() {
                    let (label, icon, enabled) = match button {
                        SideButton::Search => ("Search", None, true),
                        SideButton::Plain(label, enabled)
                        | SideButton::Toggle(label, _, enabled) => (label, None, enabled),
                        SideButton::Menu(enabled) => ("options", Some(IconId::Menu), enabled),
                    };
                    let center = at.button(i);
                    let mut color = text;
                    if !enabled {
                        color = text.gamma_multiply(DISABLED_ALPHA);
                    }
                    // By label: `modules_browser` / `search` is the Search button's id.
                    let button_id = id.with(label.to_lowercase());
                    let response = outline_circle_button(ui, button_id, center, d, color, m);
                    if response.clicked() && enabled {
                        match button {
                            SideButton::Search => {
                                match self.search.shown() {
                                    true => self.search.end(),
                                    false => self.search.start(),
                                }
                                self.refreshed();
                                click = click.or(selecting);
                            }
                            _ => click = Some(PanelClick::Button(i)),
                        }
                    }
                    let on = match button {
                        SideButton::Search => self.search.shown(),
                        SideButton::Toggle(_, on, _) => on,
                        _ => false,
                    };
                    if on {
                        painter.circle_filled(center, d / 2.0, text);
                        color = ink;
                    }
                    match icon {
                        Some(icon) => {
                            draw_icon(&painter, response.rect(), icon, color, MENU_ICON, m)
                        }
                        None => {
                            let (rect, align) = (response.rect(), Align2::CENTER_CENTER);
                            shrink(&painter, m, rect, align, label, BUTTON_LABEL_PT, color);
                        }
                    }
                }

                let row_h = m.round_px(m.u(search_bar::ROW_H));
                let mut list = at.list;
                // The sample strip takes the panel's bottom; the list shrinks by its height.
                if let Some(strip) = &mut self.sample {
                    list.max.y -= m.u(STRIP_H);
                    strip.show(ui, cx, at.panel, id);
                }
                // As do the keys.
                if let Some(keys) = &mut self.keys {
                    list.max.y -= m.u(KEYS_H);
                    keys.show(ui, cx, at.panel, id);
                }
                if self.search.shown() {
                    list.min.y += m.u(search_bar::DROP);
                    if self.search.show(ui, cx, field, browser) {
                        self.refreshed();
                    }
                }

                if let Some(prompt) = &mut self.prompt {
                    let label = list.with_max_y(list.top() + m.u(CRUMB_H));
                    let field = Rect::from_x_y_ranges(
                        list.x_range(),
                        label.bottom()..=label.bottom() + row_h,
                    );
                    list.min.y = field.bottom();
                    let font = m.font_id(FontSize::Pt8);
                    let left = label.left_center() + vec2(m.u(PAD_X), 0.0);
                    painter.text(left, Align2::LEFT_CENTER, prompt.title, font, text);
                    painter.rect_filled(field, 0.0, c.control_fill.to_color32());
                    let field_id = id.with("prompt");
                    if prompt.focus {
                        // The cursor at the end of the name, not where the last name field left it.
                        let mut state = TextEditState::load(ui.ctx(), field_id).unwrap_or_default();
                        let end = CCursor::new(prompt.text.chars().count());
                        state.cursor.set_char_range(Some(CCursorRange::one(end)));
                        state.store(ui.ctx(), field_id);
                    }
                    let edit = TextEdit::singleline(&mut prompt.text)
                        .id(field_id)
                        .char_limit(NAME_LIMIT)
                        .frame(false)
                        .font(m.font_id(FontSize::Pt10))
                        .text_color(text)
                        .margin(vec2(m.u(PAD_X), 0.0))
                        .desired_width(field.width())
                        .min_size(field.size())
                        .vertical_align(Align::Center);
                    let mut response = ui.put(field, edit);
                    crate::android_text::edit(&mut response, &mut prompt.text, NAME_LIMIT);
                    if std::mem::take(&mut prompt.focus) {
                        response.request_focus();
                    }
                    // Enter names; anything else that takes the focus away drops the field.
                    if response.lost_focus() {
                        match ui.input(|i| i.key_pressed(Key::Enter)) {
                            true => click = Some(PanelClick::Enter),
                            false => self.prompt = None,
                        }
                    }
                }

                let rows = rows(self.search.query());
                let (pick, strip) = match mode {
                    List::Rows => self.draw_list(
                        ui, cx, id, list, rows, selecting, checks, selectable, typing, keys,
                    ),
                    List::Grid(grid) => (self.draw_grid(ui, cx, id, list, rows, grid), None),
                };
                click = pick.or(click);
                focus::close(ctx, browser_id);
                // The audition strip is no part of the browser: a focus target of its own, over the picked row, in
                // view or not.
                if let (true, Some(rect)) = (self.audition.on, strip) {
                    focus::register(ui, strip_id, rect, focus::Kind::Container);
                }
            });
        // The slide, on what the panel drew this frame (its layer only).
        ctx.transform_layer_shapes(
            LayerId::new(Order::Foreground, id),
            TSTransform::from_translation(vec2(dx, 0.0)),
        );
        if click.is_some() {
            // Nothing else redraws the screen without the panel, or with its new rows.
            ctx.request_repaint();
        }
        click
    }

    /// Draws `rows` as the list, scrolled up and down: `selecting` is the lit toggle that leaves select mode (a click
    /// on a row is then only a selection), `checks` how far the checkboxes have grown in, `selectable` whether a
    /// secondary tap opens a row's menu, and `typing` whether a text field has the keys (else Enter is the audition
    /// strip's). Returns the click, and the picked item's rect while the audition strip is on (the caller registers
    /// the strip over it, outside the browser's focus).
    #[allow(clippy::too_many_arguments)]
    fn draw_list<'r, T: Copy>(
        &mut self,
        ui: &mut Ui,
        cx: &UiCtx,
        id: Id,
        list: Rect,
        rows: Vec<PanelRow<'r, T>>,
        selecting: Option<PanelClick<T>>,
        checks: Option<f32>,
        selectable: bool,
        typing: bool,
        keys: &'static keymap::Keymap,
    ) -> (Option<PanelClick<T>>, Option<Rect>) {
        let (c, m) = (&cx.theme.colors, cx.m);
        let text = c.text.to_color32();
        let row_h = m.round_px(m.u(search_bar::ROW_H));
        let (rows_id, strip_id) = (id.with("rows"), id.with("audition"));
        let mut click = None;
        // Drags and the wheel scroll; rows sense clicks only, so a drag that starts on one still scrolls.
        let content_h = rows.len() as f32 * row_h;
        if std::mem::take(&mut self.reveal)
            && let Some(i) = rows.iter().position(|r| r.picked)
        {
            let top = i as f32 * row_h;
            let shown = self.scroll_y.max(top + row_h - list.height());
            self.scroll_y = shown.min(top);
        }
        let drag = ui.interact(list, id.with("list"), Sense::drag());
        let mut moved = drag.drag_delta().y;
        // A row dragged out of the list leaves it where it is.
        if crate::ui::file_drag::dragging(ui.ctx()) {
            moved = 0.0;
        } else if drag.contains_pointer() {
            moved += ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.scroll_y =
            (self.scroll_y - moved).clamp(0.0, (content_h - list.height()).max(0.0));
        let scroll = m.round_px(self.scroll_y);

        let painter = ui.painter_at(list);
        focus::open(ui, rows_id, list);
        // The picked row's full rect, what a click on it gives, its index and name, for the audition strip.
        let mut picked = None;
        // The flashing row's full rect, when it shows.
        let mut flashed = None;
        let now = ui.input(|i| i.time);
        for (i, row) in rows.into_iter().enumerate() {
            let top = list.top() - scroll + i as f32 * row_h;
            let rect = Rect::from_x_y_ranges(list.x_range(), top..=top + row_h);
            let item = !row.folder && row.picked;
            if let (true, RowKind::Enabled(pick) | RowKind::Selected(pick)) =
                (item, &row.kind)
            {
                picked = Some((rect, *pick, i, row.name));
            }
            if top >= list.bottom() || top + row_h <= list.top() {
                continue;
            }
            let mut look = RowLook {
                name: row.name,
                place: row.sub,
                font: ROW_FONT,
                ink: text,
                current: row.picked && !(item && self.audition.loading),
                pressed: false,
                hovered: false,
                select: None,
                bold: false,
                mark: row.mark,
                star: None,
            };
            match row.kind {
                RowKind::Section => {
                    painter.rect_filled(rect, 0.0, text.gamma_multiply(SECTION_ALPHA));
                    let label = rect.with_min_x(rect.left() + m.u(SECTION_PAD));
                    let font = m.font_id(SECTION_FONT);
                    let paint = || {
                        truncated(
                            &painter,
                            label,
                            Align2::LEFT_CENTER,
                            row.name,
                            font.clone(),
                            text,
                            0,
                        );
                    };
                    // The app's grouping (`FILTER` → 滤波器) unless the row is content (`raw`).
                    if row.raw {
                        crate::i18n::untranslated(paint);
                    } else {
                        paint();
                    }
                    continue;
                }
                RowKind::Enabled(pick) | RowKind::Selected(pick) => {
                    let row_id = id.with(("row", i));
                    let response = crate::ui::focus::interact(
                        ui,
                        rect.intersect(list),
                        row_id,
                        Sense::click(),
                    );
                    if !row.folder && crate::ui::file_drag::row_dragged(ui, &response, m) {
                        click = Some(PanelClick::Drag(pick));
                    }
                    if response.clicked() {
                        click = Some(PanelClick::Row(pick));
                        // Row flash on pick: every tap on an item row starts it over, a re-tap of the
                        // picked row too; a tap in select mode only selects.
                        if !row.folder && selecting.is_none() {
                            self.flash = Some((i, row.name.to_owned(), now));
                        }
                    }
                    if selectable && response.secondary_clicked() {
                        let at = response.interact_pointer_pos().unwrap_or(rect.center());
                        click = Some(PanelClick::Context(pick, at));
                    }
                    look.pressed = response.is_pointer_button_down_on();
                    look.hovered = crate::ui::widgets::hovered(ui, &response);
                    let selected = matches!(row.kind, RowKind::Selected(_));
                    look.select = checks.map(|t| (t, selected));
                }
                RowKind::Disabled => {
                    look.ink = text.gamma_multiply(DISABLED_ALPHA);
                    look.select = checks.map(|t| (t, false));
                }
            }
            if (self.flash.as_ref()).is_some_and(|(f, name, _)| *f == i && name == row.name)
            {
                flashed = Some(rect);
            }
            match row.raw {
                true => crate::i18n::untranslated(|| {
                    search_bar::paint_row(&painter, cx, rect, &look)
                }),
                false => search_bar::paint_row(&painter, cx, rect, &look),
            }
        }
        focus::close(ui.ctx(), rows_id);
        // The loading pulse over the picked row, the audition strip's or not (a Slicer's or a sample picker's
        // pick decoding on the worker pulses too).
        let shown = picked.filter(|(rect, ..)| rect.intersect(list).is_positive());
        if let Some((rect, ..)) = shown {
            self.audition.paint(&painter, cx, rect, now);
        }
        if self.audition.on {
            // Over the picked row, after it: it takes the touch before the row does.
            if let Some((rect, ..)) = shown {
                ui.interact(rect.intersect(list), strip_id, Sense::click_and_drag());
            }
            if ui.input(focus_lost) {
                self.audition.release();
            }
            let steps = fingers(ui, strip_id);
            let tapped = steps.iter().any(|s| matches!(s, Finger::Down(..)));
            if self.audition.touch(&steps, picked.map(|(rect, ..)| rect))
                && let Some((_, pick, ..)) = picked
            {
                click = Some(PanelClick::Row(pick));
            }
            // Enter is the strip's while it has the focus; a note it holds goes as the focus leaves.
            let (pressed, down) = match focus::focused(ui.ctx()) == Some(strip_id) && !typing {
                true => {
                    ui.ctx().input_mut(|i| (keys.consume_press(i, "open"), keys.down(i, "open")))
                }
                false => (false, false),
            };
            self.audition.key(pressed, down);
            // Row flash on pick: the strip takes a re-tap of the picked row and Enter on it (they play it):
            // those flash it too.
            if let (true, Some((_, _, i, name))) = (tapped || pressed, picked) {
                self.flash = Some((i, name.to_owned(), now));
            }
        }
        // Row flash on pick, over the row and whatever marks it (the loading pulse), from the frame after the
        // tap: a picker that closes on its pick shows no flash at all. It repaints only while it runs.
        if let Some((.., t0)) = self.flash {
            let left = 1.0 - ((now - t0) / FLASH_S) as f32;
            match left > 0.0 {
                true => {
                    if let (true, Some(rect)) = (now > t0, flashed) {
                        let fill = text.gamma_multiply(FLASH_ALPHA * left);
                        painter.rect_filled(rect, 0.0, fill);
                    }
                    ui.ctx().request_repaint();
                }
                false => self.flash = None,
            }
        }
        // Over the rows: a finger on the thumb drags it (#111).
        let (bar, u) = (id.with("scrollbar"), m.u(1.0));
        scroller::list_scrollbar(ui, bar, list, u, content_h, &mut self.scroll_y, text);
        (click, picked.map(|(rect, ..)| rect))
    }

    /// Draws `rows` in `grid`: `grid` rows down a column, the next column to its right, and so across; nothing goes up
    /// and down (a panel too short shrinks the rows). A drag or the wheel scrolls the columns sideways, the thin bar
    /// along the list's bottom showing where in them the list is, and a column out of view is neither drawn nor
    /// touched. A cell is a row of the list: the current patch's is inverted.
    fn draw_grid<'r, T: Copy>(
        &mut self,
        ui: &mut Ui,
        cx: &UiCtx,
        id: Id,
        list: Rect,
        rows: Vec<PanelRow<'r, T>>,
        grid: Grid,
    ) -> Option<PanelClick<T>> {
        let (m, text) = (cx.m, cx.theme.colors.text.to_color32());
        // The grid fills the list's width, a margin short on the right; the bar takes its bottom, its cells stopping
        // above it.
        let view = list.with_max_x((list.right() - m.u(GRID_MARGIN)).max(list.left()));
        let cells = view.with_max_y((view.bottom() - m.u(GRID_PAD)).max(view.top()));
        let rows_n = grid.rows.max(1);
        let columns = rows.len().div_ceil(rows_n);
        let content_w = columns as f32 * grid.column_w;
        if content_w <= 0.0 {
            return None;
        }
        // A panel too short for the rows shrinks them rather than cut them off: the grid never scrolls up and down.
        let row_h = grid.row_h.min(cells.height() / rows_n as f32).max(0.0);
        if row_h <= 0.0 {
            return None;
        }
        // The current patch's column, just into view as the panel opens.
        if std::mem::take(&mut self.reveal)
            && let Some(i) = rows.iter().position(|r| r.picked)
        {
            let left = (i / rows_n) as f32 * grid.column_w;
            let shown = self.scroll_x.max(left + grid.column_w - view.width());
            self.scroll_x = shown.min(left);
        }
        // A drag or the wheel scrolls the columns: across, and the wheel either way, as the grid has no other axis.
        let drag = ui.interact(view, id.with("grid"), Sense::drag());
        if !crate::ui::file_drag::dragging(ui.ctx()) && drag.contains_pointer() {
            let wheel = ui.input(|i| i.smooth_scroll_delta);
            self.scroll_x -= drag.drag_delta().x + wheel.x + wheel.y;
        }
        self.scroll_x = self
            .scroll_x
            .clamp(0.0, (content_w - view.width()).max(0.0));
        let scroll = m.round_px(self.scroll_x);
        let painter = ui.painter_at(view);
        let rows_id = id.with("rows");
        focus::open(ui, rows_id, view);
        let mut click = None;
        for (i, row) in rows.into_iter().enumerate() {
            let (col, r) = (i / rows_n, i % rows_n);
            let left = view.left() - scroll + col as f32 * grid.column_w;
            let top = cells.top() + r as f32 * row_h;
            let cell = Rect::from_min_size(pos2(left, top), vec2(grid.column_w, row_h));
            // The inset leaves a gap between two names; a name's highlight stays inside it. A short row keeps a
            // slimmer one rather than turn inside out.
            let pad = m.u(GRID_PAD) / 2.0;
            let rect = cell.shrink2(vec2(pad, pad.min(row_h / 4.0)));
            if !rect.intersects(view) {
                continue;
            }
            let pick = match row.kind {
                RowKind::Enabled(pick) | RowKind::Selected(pick) => pick,
                // The patches have no sections, and nothing there is disabled.
                RowKind::Section | RowKind::Disabled => continue,
            };
            // `row`, as the list's rows: a picker's automation clicks a grid cell as a row.
            let cell_id = id.with(("row", i));
            let response =
                crate::ui::focus::interact(ui, rect.intersect(view), cell_id, Sense::click());
            if response.clicked() {
                click = Some(PanelClick::Row(pick));
            }
            let look = RowLook {
                name: row.name,
                place: None,
                font: ROW_FONT,
                ink: text,
                current: row.picked,
                pressed: response.is_pointer_button_down_on(),
                hovered: crate::ui::widgets::hovered(ui, &response),
                select: None,
                bold: false,
                mark: None,
                star: None,
            };
            match row.raw {
                true => crate::i18n::untranslated(|| {
                    search_bar::paint_row(&painter, cx, rect, &look)
                }),
                false => search_bar::paint_row(&painter, cx, rect, &look),
            }
        }
        focus::close(ui.ctx(), rows_id);
        // Over the cells: a finger on the thumb drags them (#111).
        let bar = id.with("scrollbar x");
        grid_scrollbar(ui, bar, view, m, content_w, &mut self.scroll_x, text);
        click
    }

    /// The search ends as a found folder opens: the bar hides, its query cleared, the list refreshed.
    pub(crate) fn end_search(&mut self) {
        self.search.end();
        self.refreshed();
    }

    /// The list was refreshed (a search, a folder entered or left, a sort, select mode): the audition strip turns off
    /// and the sample strip stops.
    pub(crate) fn refreshed(&mut self) {
        // The rows change: no flash stays on what is now another row.
        self.flash = None;
        self.audition.off();
        if let Some(strip) = &mut self.sample {
            strip.stop();
        }
    }
}

/// A grid's scrollbar: [`GRID_BAR_W`] thick along the view's whole bottom edge, in `text` at [`GRID_BAR_ALPHA`], for
/// `content_w` points of columns scrolled `offset` across. It shows only while the columns are wider than the view; a
/// finger grabs the thumb within [`GRID_GRAB`] of the view's bottom and drags the columns ([`scroller::scrollbar`]).
fn grid_scrollbar(
    ui: &mut Ui,
    id: Id,
    view: Rect,
    m: &Metrics,
    content_w: f32,
    offset: &mut f32,
    text: Color32,
) {
    let mut axis = scroller::Axis {
        pos: f64::from(*offset),
        zoom: 1.0,
        range: [0.0, f64::from(content_w)],
        zoom_range: [1.0; 2],
        view: view.x_range(),
    };
    let bar = view.with_min_y(view.bottom() - m.u(GRID_BAR_W));
    let ink = text.gamma_multiply(GRID_BAR_ALPHA);
    scroller::scrollbar(ui, id, bar, m.u(GRID_GRAB), &mut axis, ink);
    *offset = axis.pos as f32;
}

#[cfg(test)]
mod tests;
