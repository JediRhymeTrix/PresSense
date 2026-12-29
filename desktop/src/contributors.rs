//! Shared About contributors. Bundled bytes only; browser access is click-only.
use eframe::egui;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const BUNDLED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/contributors.snapshot"));
const MAGIC: &[u8] = b"PSCO1\n";
const REPO_ID: u64 = 1480203745;
const OWNER_ID: u64 = 26216205;
const OWNER: &str = "JediRhymeTrix";
const SIDE: usize = 48;
const RGBA: usize = SIDE * SIDE * 4;
const CAP: usize = 32;

#[derive(Clone)]
struct Credit {
    id: u64,
    login: String,
    owner: bool,
    photo: Option<&'static [u8]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest { schema: u32, repository_id: u64, source: String, roster: Vec<Row> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row { id: u64, login: String, owner: bool, avatar_sha256: Option<String> }

fn valid_login(login: &str) -> bool {
    let mut bytes = login.bytes();
    (1..=39).contains(&login.len()) && bytes.next().is_some_and(|b| b.is_ascii_alphanumeric()) &&
        bytes.all(|b| b.is_ascii_alphanumeric() || b == b'-') &&
        !login.ends_with('-') && !login.contains("--")
}
fn attributed_person(login: &str) -> bool {
    !matches!(login.to_ascii_lowercase().as_str(), "noreply" | "no-reply" |
        "github-actions" | "web-flow" | "dependabot" | "renovate" | "github")
}
fn profile_url(login: &str) -> Option<String> {
    (valid_login(login) && attributed_person(login)).then(|| format!("https://github.com/{login}"))
}
fn decode(data: &'static [u8]) -> Option<Vec<Credit>> {
    use std::collections::BTreeSet;
    if data.len() > 16 * 1024 + CAP * RGBA + MAGIC.len() + 4 { return None; }
    let payload = data.strip_prefix(MAGIC)?;
    let len = u32::from_le_bytes(payload.get(..4)?.try_into().ok()?) as usize;
    if len == 0 || len > 16 * 1024 { return None; }
    let manifest: Manifest = serde_json::from_slice(payload.get(4..4 + len)?).ok()?;
    let source = manifest.source;
    if manifest.schema != 1 || manifest.repository_id != REPO_ID || source.len() != 40 ||
        !source.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) ||
        !(1..=CAP).contains(&manifest.roster.len())
    { return None; }

    let mut data = payload.get(4 + len..)?;
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut result = Vec::with_capacity(manifest.roster.len());
    for (i, p) in manifest.roster.into_iter().enumerate() {
        if p.id == 0 || p.owner != (i == 0) ||
            (p.owner && (p.id != OWNER_ID || p.login != OWNER)) ||
            profile_url(&p.login).is_none() || !names.insert(p.login.to_ascii_lowercase()) ||
            !ids.insert(p.id) { return None; }
        let photo = if let Some(expected) = p.avatar_sha256 {
            let (bytes, rest) = data.split_at_checked(RGBA)?;
            data = rest;
            // Fail soft on a bad image, never on the owner/roster/path policy.
            (expected.len() == 64 && hex::encode(Sha256::digest(bytes)) == expected)
                .then_some(bytes)
        } else { None };
        result.push(Credit { id: p.id, login: p.login, owner: p.owner, photo });
    }
    data.is_empty().then_some(result)
}

fn bundled_roster() -> &'static [Credit] {
    static ROSTER: std::sync::OnceLock<Vec<Credit>> = std::sync::OnceLock::new();
    ROSTER.get_or_init(|| decode(BUNDLED).unwrap_or_else(|| vec![Credit {
        id: OWNER_ID, login: OWNER.into(), owner: true, photo: None,
    }]))
}

fn texture(ctx: &egui::Context, person: &Credit) -> Option<egui::TextureHandle> {
    let pixels = person.photo?;
    let key = egui::Id::new(("pressense-about-contributor-texture", person.id));
    // Lazy: opening About is the first time even the bundled pixels are read.
    if let Some(saved) = ctx.data(|data| data.get_temp::<egui::TextureHandle>(key)) { return Some(saved); }
    let image = egui::ColorImage::from_rgba_unmultiplied([SIDE, SIDE], pixels);
    let loaded = ctx.load_texture(format!("about-contributor-{}", person.id), image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|data| data.insert_temp(key, loaded.clone()));
    Some(loaded)
}

fn avatar(ui: &mut egui::Ui, person: &Credit, open: &mut impl FnMut(String)) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(48.0, 48.0), egui::Sense::click());
    let label = if person.owner {
        format!("Open @{} on GitHub, project owner", person.login)
    } else { format!("Open @{} on GitHub", person.login) };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, &label));
    if response.clicked() {
        if let Some(url) = profile_url(&person.login) { open(url); }
    }
    let style = ui.visuals();
    let center = rect.center();
    let inside = rect.shrink(3.0);
    let ink = style.widgets.inactive.fg_stroke.color;
    if let Some(image) = texture(ui.ctx(), person) {
        ui.painter().image(image.id(), inside,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE);
    } else {
        ui.painter().circle_filled(center, inside.width() * 0.5, style.widgets.inactive.bg_fill);
        let initial = person.login.chars().next().unwrap_or('P').to_ascii_uppercase();
        ui.painter().text(center, egui::Align2::CENTER_CENTER, initial,
            egui::FontId::proportional(19.0), ink);
    }
    if response.has_focus() || response.hovered() || person.owner {
        let (width, color) = if response.has_focus() { (2.5, ink) }
            else if person.owner { (1.5, style.selection.stroke.color) }
            else { (1.0, style.widgets.hovered.fg_stroke.color) };
        ui.painter().circle_stroke(center, rect.width() * 0.5 - 1.0, egui::Stroke::new(width, color));
    }
    response.on_hover_text(if person.owner { format!("@{} · Owner", person.login) }
        else { format!("@{}", person.login) }).on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(crate) fn render(ui: &mut egui::Ui) {
    ui.heading("Contributors");
    let ctx = ui.ctx().clone();
    row(ui, bundled_roster(), &mut |url| ctx.open_url(egui::OpenUrl::new_tab(url)));
}
fn row(ui: &mut egui::Ui, entries: &[Credit], open: &mut impl FnMut(String)) {
    let column_count = ((ui.available_width() + 6.0) / 64.0).floor().max(1.0) as usize;
    for line in entries.chunks(column_count) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for person in line {
                ui.push_id(("public-contributor", person.id), |ui| {
                    let size = egui::vec2(58.0, 68.0);
                    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Center), |ui| {
                        ui.set_min_size(size);
                        avatar(ui, person, open);
                        if person.owner { ui.strong("Owner"); }
                    });
                });
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2};

    fn fixture(ctx: &egui::Context, events: Vec<Event>, request_focus: bool,
        opened: &mut Vec<String>) -> egui::Rect
    {
        let mut bounds = egui::Rect::NOTHING;
        let _ = ctx.run(egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 180.0))),
            events, ..Default::default()
        }, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let person = &bundled_roster()[0];
                let response = avatar(ui, person, &mut |url| opened.push(url));
                bounds = response.rect;
                if request_focus { response.request_focus(); }
            });
        });
        bounds
    }

    #[test]
    fn contributors_snapshot_and_destinations_are_exact() {
        let rows = decode(BUNDLED).unwrap();
        assert_eq!((rows[0].login.as_str(), rows[0].id, rows[0].owner), (OWNER, OWNER_ID, true));
        assert_eq!(rows.iter().filter(|p| p.owner).count(), 1);
        assert!(rows[0].photo.is_some() || bundled_roster()[0].photo.is_none());
        assert_eq!(profile_url(OWNER).as_deref(), Some("https://github.com/JediRhymeTrix"));
        for value in ["../admin", "foo/bar", "anything?x=1", "a@github.com", "a:b", "a.b", "noreply", "a--b", "a-"] {
            assert!(profile_url(value).is_none(), "{value}");
        }
        assert!(decode(b"forged snapshot").is_none());
    }

    #[test]
    fn contributor_pointer_and_keyboard_share_the_same_canonical_only_action() {
        for theme in [egui::Visuals::light(), egui::Visuals::dark()] {
            let ctx = egui::Context::default();
            ctx.set_visuals(theme);
            let mut opened = Vec::new();
            let center = fixture(&ctx, vec![], false, &mut opened).center();
            let event = |pressed| Event::PointerButton {
                pos: center, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            };
            fixture(&ctx, vec![Event::PointerMoved(center), event(true)], false, &mut opened);
            fixture(&ctx, vec![event(false)], false, &mut opened);
            assert_eq!(opened, vec![profile_url(OWNER).unwrap()]);
            opened.clear();
            fixture(&ctx, vec![], true, &mut opened);
            fixture(&ctx, vec![Event::Key {
                key: Key::Enter, physical_key: None, pressed: true, repeat: false,
                modifiers: Modifiers::NONE,
            }], false, &mut opened);
            assert_eq!(opened, vec![profile_url(OWNER).unwrap()]);
        }
    }

    #[test]
    fn contributor_row_wraps_and_retains_owner_without_an_image() {
        let owner = Credit { id: OWNER_ID, login: OWNER.into(), owner: true, photo: None };
        let fixture = Credit { id: 1, login: "public-fixture".into(), owner: false, photo: None };
        let entries = [owner, fixture];
        let mut measured = Vec::new();
        for width in [80.0, 270.0] {
            let ctx = egui::Context::default();
            let _ = ctx.run(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 240.0))),
                ..Default::default()
            }, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let start = ui.cursor().min.y;
                    row(ui, &entries, &mut |_| panic!("layout cannot open a profile"));
                    measured.push(ui.cursor().min.y - start);
                });
            });
        }
        assert!(measured[0] > measured[1] + 40.0, "{measured:?}");
    }
}
