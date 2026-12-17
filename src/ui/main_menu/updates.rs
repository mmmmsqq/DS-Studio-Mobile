//! The UPDATES tab (#66), not on the web, which is always current. One page that scrolls, as PROJECT does:
//! - a bug-report note at the top (the e-mail address and the group number copy on a tap);
//! - `Version <this>` with `Check now` at its right, and what the check found: the latest version or why it failed;
//! - for a newer release, `Install <version>` (Android) or `Download <version>` (desktop), its progress in the
//!   button, and `Release page`; then what the download did;
//! - `Check for updates automatically`;
//! - `Sound library:`, its own version installed (or `Not installed`) and the newest one this build reads, with
//!   `Download sound library` without one or `Update sound library to <version>` while a newer one is out, and on
//!   Android `Download sounds over mobile data`;
//! - the latest release's notes;
//! - `About:` the app and its licence (GPL-3.0, the whole distribution), and where the notices are.
//!
//! The work runs in [`crate::update`], on workers: the tab only shows [`update::status`] and starts it.

use std::time::Duration;

use eframe::egui::{Align2, Id, Rect, Sense, Ui, pos2, vec2};

use super::{MainMenuAction, light_button, scroll};
use crate::content::install::{self, SHIPPED_RELEASE};
use crate::metrics::FontSize;
use crate::settings::Settings;
use crate::ui::UiCtx;
use crate::ui::scroller::Scroller;
use crate::ui::widgets::{Control, ParamMenu, Pill, pill_toggle, text_label as label};
use crate::update::{self, Job, Status};

// Sizes in U.
const LINE_H: f32 = 1.0;
const HEADER_H: f32 = 1.25;
const BUTTON_H: f32 = 1.25;
const BUTTON_W: f32 = 6.0;
const TOGGLE_H: f32 = 1.5;
const GAP: f32 = 0.25;
/// Where this build's source code is published: the About section's link (a tap opens the browser).
const SOURCE_URL: &str = "https://github.com/mmmmsqq/DS-Studio-Mobile";
/// The project's website: the About section's other link.
const WEBSITE_URL: &str = "https://mmmmsqq.github.io/DS-Studio-Mobile/";
/// The dividers' alpha (`text`), as PROJECT's.
const DIVIDER_ALPHA: f32 = 0.18;

/// The tab's state: how far it is scrolled.
#[derive(Default)]
pub(super) struct UpdatesTab {
    scroll: f32,
    /// The page's touch and fling ([`scroll`]).
    kinetic: Scroller,
    /// The page's height in the last frame, for the scroll range.
    content_h: f32,
}

/// The update's button label: `Install` on Android, which installs it, `Download` elsewhere.
const INSTALL: &str = if cfg!(target_os = "android") {
    "Install"
} else {
    "Download"
};

/// What the check found, in a line.
fn found(status: &Status) -> String {
    match (&status.latest, &status.check_failed) {
        _ if status.checking => "Checking for updates...".into(),
        (_, Some(why)) => format!("Could not check for updates. {why}"),
        (Some(latest), _) if latest.newer() => {
            format!("Version {} is available.", latest.version())
        }
        (Some(_), _) => "This is the latest version.".into(),
        (None, _) => "Not checked yet.".into(),
    }
}

/// The sound library's state, in a line, and the label of the button that fetches it, where one shows: `Download
/// sound library` without one (or with one cut short), `Update sound library to <version>` while a newer one this
/// build reads is out ([`update::sounds_wanted`]); none while the installed one is the newest, or one is downloading.
fn sounds(status: &Status) -> (String, Option<String>) {
    let bundle = crate::content::factory().bundle.as_deref();
    let installed = bundle.map(|b| b.index.release.as_str());
    let newest = (status.sounds_latest.clone()).unwrap_or_else(|| SHIPPED_RELEASE.trim().into());
    let download = "Download sound library".to_owned();
    let button = match installed {
        None => Some(download),
        Some(v) if install::older(v, &newest) => Some(format!("Update sound library to {newest}")),
        Some(_) if install::needed(bundle) => Some(download),
        Some(_) => None,
    };
    let mb = |bytes: u64| bytes.div_ceil(1_000_000);
    let line = match &status.sounds {
        Job::Running(..) if status.waiting_for_wifi => "Waiting for Wi-Fi to download it.".into(),
        Job::Running(done, total) if status.copying_sounds => {
            format!(
                "Copying the app's own sounds {}.",
                Job::percent(*done, *total)
            )
        }
        Job::Running(done, total) => {
            let percent = Job::percent(*done, *total);
            format!(
                "Downloading {percent} ({} of {} MB).",
                mb(*done),
                mb(*total)
            )
        }
        Job::Done(done) => done.clone(),
        Job::Failed(why) => format!("Could not download it. {why}"),
        Job::Idle => match installed {
            None => format!("Not installed. Version {newest} is available."),
            Some(v) if install::older(v, &newest) => {
                format!("Version {v} is installed. Version {newest} is available.")
            }
            Some(v) if button.is_some() => format!("Version {v} is incomplete."),
            Some(v) if status.sounds_latest.is_some() => format!("Version {v}, the newest."),
            Some(v) => format!("Version {v}."),
        },
    };
    let idle = matches!(status.sounds, Job::Idle | Job::Failed(_));
    (line, button.filter(|_| idle && install::dir().is_some()))
}

/// Release notes as text: Markdown's heading marks and carriage returns gone.
fn notes(body: &str) -> String {
    let lines = body
        .lines()
        .map(|line| line.trim_start_matches('#').trim_start());
    lines.collect::<Vec<_>>().join("\n").trim().to_owned()
}

impl UpdatesTab {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        cx: &UiCtx,
        area: Rect,
        settings: &mut Settings,
    ) -> Option<MainMenuAction> {
        let m = cx.m;
        let text = cx.theme.colors.text.to_color32();
        let id = Id::new("main_menu_updates");
        let status = update::status();
        if status.checking || status.update.running() || status.sounds.running() {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
        let mut action = None;
        let offset = scroll(
            ui,
            id.with("scroll"),
            m.u(1.0),
            &mut self.kinetic,
            area,
            self.content_h,
            &mut self.scroll,
        );
        let outer_clip = ui.clip_rect();
        ui.set_clip_rect(outer_clip.intersect(area));
        let top = area.top() - offset;
        let mut y = top;
        let mut band = |h: f32| {
            let r = Rect::from_x_y_ranges(area.x_range(), y..=y + h);
            y += h;
            r
        };
        let line = |ui: &Ui, rect: Rect, s: &str, font| {
            label(ui, cx, rect, s, font, Align2::LEFT_CENTER, text);
        };
        let divider = |ui: &Ui, rect: Rect| {
            let y = m.floor_px(rect.center().y);
            let rule = Rect::from_x_y_ranges(rect.x_range(), y..=y + 1.0 / m.ppp());
            (ui.painter()).rect_filled(rule, 0.0, text.gamma_multiply(DIVIDER_ALPHA));
        };
        // A toggle of `on`, its label right of its pill.
        let toggle = |ui: &mut Ui, rect: Rect, name: &str, on: &mut bool| {
            let c = Control {
                menu: ParamMenu::Unbound,
                label_font: FontSize::Pt10,
                ..Control::new(id.with(name), rect, name, text, 0.0)
            };
            let pill = Pill {
                label_right: true,
                ..Pill::default()
            };
            let mut v = if *on { 1.0 } else { 0.0 };
            let changed = pill_toggle(ui, cx, &c, pill, &mut v, |_| String::new()).changed();
            if changed {
                *on = v >= 0.5;
            }
        };
        let button_w = m.u(BUTTON_W).min((area.width() - m.u(GAP)) / 2.0);

        // Bug reports at the top: how to report one; the e-mail address and the group number copy to the clipboard
        // on a tap (a rule under each marks it as a link).
        let wrap = |ui: &Ui, s: &str, band: &mut dyn FnMut(f32) -> Rect| {
            let font = m.font_id(FontSize::Pt10);
            let galley = (ui.painter()).layout(s.to_owned(), font, text, area.width());
            let at = band(galley.size().y);
            ui.painter().galley(pos2(at.left(), at.top()), galley, text);
            band(m.u(GAP));
        };
        let copy_row = |ui: &Ui, value: &str, band: &mut dyn FnMut(f32) -> Rect| -> bool {
            let font = m.font_id(FontSize::Pt10);
            let galley = (ui.painter()).layout(value.to_owned(), font, text, area.width());
            let at = band(galley.size().y);
            ui.painter().galley(pos2(at.left(), at.top()), galley, text);
            let y = at.bottom() + 0.25;
            let rule = Rect::from_x_y_ranges(area.x_range(), y..=y + 1.0 / m.ppp());
            ui.painter().rect_filled(rule, 0.0, text.gamma_multiply(0.45));
            let hit = Rect::from_x_y_ranges(area.x_range(), at.top()..=rule.bottom());
            band(m.u(GAP));
            crate::ui::focus::interact(ui, hit, id.with(("about_copy", value)), Sense::click()).clicked()
        };
        wrap(ui, "For bug reports, please send how the bug is triggered and what kind of bug it is to:", &mut band);
        if copy_row(ui, "DSStudio.com@163.com", &mut band) {
            ui.ctx().copy_text("DSStudio.com@163.com".to_owned());
        }
        wrap(ui, "You can also join the group chat for a quick report:", &mut band);
        if copy_row(ui, "784659703", &mut band) {
            ui.ctx().copy_text("784659703".to_owned());
        }
        wrap(ui, "This is currently a beta version and may contain some bugs. Thank you for your patience.", &mut band);
        divider(ui, band(m.u(GAP * 2.0)));

        // This version and `Check now`.
        let row = band(m.u(HEADER_H));
        let check = Rect::from_x_y_ranges(row.right() - button_w..=row.right(), row.y_range());
        let this = format!("Version {}", super::version());
        line(ui, row.with_max_x(check.left()), &this, FontSize::Pt12);
        let checking = status.checking;
        if light_button(ui, cx, id.with("check"), check, "Check now", !checking) {
            update::check(false);
        }
        band(m.u(GAP));
        line(ui, band(m.u(LINE_H)), &found(&status), FontSize::Pt10);

        // The newer release: its download and its page.
        if let Some(latest) = &status.latest {
            band(m.u(GAP));
            let row = band(m.u(BUTTON_H));
            let left = Rect::from_x_y_ranges(row.left()..=row.left() + button_w, row.y_range());
            let right = left.translate(vec2(button_w + m.u(GAP), 0.0));
            if latest.newer() {
                let asset = latest.asset().is_some();
                let name = match &status.update {
                    Job::Running(done, total) if status.copying_sounds => {
                        format!("Keeping sounds {}", Job::percent(*done, *total))
                    }
                    Job::Running(done, total) => {
                        format!("Downloading {}", Job::percent(*done, *total))
                    }
                    _ => format!("{INSTALL} {}", latest.version()),
                };
                let ready = asset && !status.update.running();
                if light_button(ui, cx, id.with("install"), left, &name, ready) {
                    update::install();
                }
                let told = match &status.update {
                    Job::Done(done) => Some(done.clone()),
                    Job::Failed(why) => Some(format!("Could not download it. {why}")),
                    _ if !asset => {
                        Some("No download for this system: see the release page.".into())
                    }
                    _ => None,
                };
                if light_button(ui, cx, id.with("page"), right, "Release page", true) {
                    action = Some(MainMenuAction::OpenLink(latest.html_url.clone()));
                }
                if let Some(told) = told {
                    band(m.u(GAP));
                    line(ui, band(m.u(LINE_H)), &told, FontSize::Pt10);
                }
            } else if light_button(ui, cx, id.with("page"), left, "Release page", true) {
                action = Some(MainMenuAction::OpenLink(latest.html_url.clone()));
            }
        }
        band(m.u(GAP));
        let auto = band(m.u(TOGGLE_H));
        toggle(
            ui,
            auto,
            "Check for updates automatically",
            &mut settings.check_updates,
        );

        // The sound library.
        divider(ui, band(m.u(GAP * 2.0)));
        line(ui, band(m.u(HEADER_H)), "Sound library:", FontSize::Pt12);
        let (state, button) = sounds(&status);
        line(ui, band(m.u(LINE_H)), &state, FontSize::Pt10);
        if let Some(label) = button {
            band(m.u(GAP));
            let row = band(m.u(BUTTON_H));
            let at = Rect::from_x_y_ranges(row.left()..=row.left() + button_w, row.y_range());
            if light_button(ui, cx, id.with("sounds"), at, &label, true) {
                update::download_sounds();
            }
        }
        if cfg!(target_os = "android") {
            band(m.u(GAP));
            let row = band(m.u(TOGGLE_H));
            let name = "Download sounds over mobile data";
            toggle(ui, row, name, &mut settings.sounds_mobile_data);
        }

        // About and the open-source licence (APP-ABOUT.md): what the app is, its licence, the source, the upstream
        // projects and the icon's attribution. A paragraph wraps to the page's width.
        divider(ui, band(m.u(GAP * 2.0)));
        let about_font = m.font_id(FontSize::Pt10);
        let mut paragraph = |ui: &Ui, text_s: &str, band: &mut dyn FnMut(f32) -> Rect| {
            let galley = (ui.painter()).layout(text_s.to_owned(), about_font.clone(), text, area.width());
            let at = band(galley.size().y);
            ui.painter().galley(pos2(at.left(), at.top()), galley, text);
            band(m.u(GAP));
        };
        line(ui, band(m.u(HEADER_H)), "About DS Studio Mobile", FontSize::Pt12);
        line(
            ui,
            band(m.u(LINE_H)),
            &format!("{} {}", crate::i18n::tr("Version"), super::version()),
            FontSize::Pt10,
        );
        band(m.u(GAP));
        for s in [
            "DS Studio Mobile is an independent open-source Android music workstation, based on Honeydew, Lemon Studio and Gridline and other projects, with the DS plugin series and a Chinese interface.",
            "This project is not affiliated with, authorised or endorsed by Image-Line, FabFilter, iZotope, Waves, Antares, Xfer Records or any other company or brand.",
        ] {
            paragraph(ui, s, &mut band);
        }
        band(m.u(GAP));
        line(ui, band(m.u(HEADER_H)), "Licence", FontSize::Pt12);
        for s in [
            "DS Studio Mobile as a whole is released under the GNU General Public License v3.0.",
            "You may copy, modify and redistribute the software; any redistribution must:",
            "- provide the complete corresponding source code;",
            "- keep the GPL licence and copyright notices;",
            "- keep the third-party notices and licence texts;",
            "- add no conditions that restrict the rights the GPL grants.",
            "The software is provided “as is”, without any express or implied warranty.",
        ] {
            paragraph(ui, s, &mut band);
        }
        band(m.u(GAP));
        line(ui, band(m.u(HEADER_H)), "Source code", FontSize::Pt12);
        // A link row: the address with a rule under it, the whole row its tap target; a tap opens the browser.
        let link = |ui: &Ui, url: &str, band: &mut dyn FnMut(f32) -> Rect| -> bool {
            let galley =
                (ui.painter()).layout(url.to_owned(), about_font.clone(), text, area.width());
            let at = band(galley.size().y);
            ui.painter().galley(pos2(at.left(), at.top()), galley, text);
            let y = at.bottom() + 0.25;
            let rule = Rect::from_x_y_ranges(area.x_range(), y..=y + 1.0 / m.ppp());
            ui.painter().rect_filled(rule, 0.0, text.gamma_multiply(0.45));
            let hit = Rect::from_x_y_ranges(area.x_range(), at.top()..=rule.bottom());
            band(m.u(GAP));
            crate::ui::focus::interact(ui, hit, id.with(("about_url", url)), Sense::click()).clicked()
        };
        if link(ui, SOURCE_URL, &mut band) {
            action = Some(MainMenuAction::OpenLink(SOURCE_URL.to_owned()));
        }
        line(ui, band(m.u(HEADER_H)), "Website", FontSize::Pt12);
        if link(ui, WEBSITE_URL, &mut band) {
            action = Some(MainMenuAction::OpenLink(WEBSITE_URL.to_owned()));
        }
        // The three documents open in their own dialog; a rule under the row marks it as a link.
        for (label, doc) in [
            ("Full licence: LICENSE.txt", crate::ui::views::licence::Doc::Licence),
            (
                "Third-party notices: THIRD_PARTY_NOTICES.md",
                crate::ui::views::licence::Doc::Notices,
            ),
            (
                "Trademark notice: TRADEMARKS.md",
                crate::ui::views::licence::Doc::Trademarks,
            ),
        ] {
            let galley = (ui.painter()).layout(label.to_owned(), about_font.clone(), text, area.width());
            let at = band(galley.size().y);
            ui.painter().galley(pos2(at.left(), at.top()), galley, text);
            let y = at.bottom() + 0.25;
            let rule = Rect::from_x_y_ranges(area.x_range(), y..=y + 1.0 / m.ppp());
            ui.painter().rect_filled(rule, 0.0, text.gamma_multiply(0.45));
            let hit = Rect::from_x_y_ranges(area.x_range(), at.top()..=rule.bottom());
            let response = crate::ui::focus::interact(
                ui,
                hit,
                id.with(("about_doc", doc.title())),
                Sense::click(),
            );
            if response.clicked() {
                action = Some(MainMenuAction::AboutDoc(doc));
            }
            band(m.u(GAP));
        }
        band(m.u(GAP));
        line(ui, band(m.u(HEADER_H)), "Upstream projects", FontSize::Pt12);
        for s in [
            "- Honeydew (GPL-3.0-or-later): the engine, interface and project formats",
            "- Lemon Studio (GPL-3.0-or-later): plugins and audio technology",
            "- Gridline (GPL-3.0): part of the DSP, plugins and editors",
            "- Audio Plugins For Android (MIT)",
            "- Kotlin, kotlinx-coroutines (Apache-2.0)",
            "- Inter, JetBrains Mono, Open Sans (SIL OFL 1.1)",
            "- Droid Sans Fallback (Apache-2.0)",
            "- Sound libraries: Greg Sullivan’s E-Pianos (CC BY 3.0), MuseScore_General (MIT) and a large amount of CC0 material; the full list is in the “Sound libraries and sound material” section of THIRD_PARTY_NOTICES.md",
        ] {
            paragraph(ui, s, &mut band);
        }
        band(m.u(GAP));
        line(ui, band(m.u(HEADER_H)), "Icons and trademarks", FontSize::Pt12);
        for s in [
            "The app icon is derived from “Melon” by afitrose (Free for commercial use WITH ATTRIBUTION).",
            "Other product names and trademarks belong to their respective owners.",
        ] {
            paragraph(ui, s, &mut band);
        }
        self.content_h = y - top;
        ui.set_clip_rect(outer_clip);
        action
    }
}
