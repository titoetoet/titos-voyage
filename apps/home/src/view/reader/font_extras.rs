//! Book fonts from the extras' catalog (docs/titos/EXTRAS.md), offered in the reader's
//! Typeface grid beside the fonts already on the Kindle: the catalog as Settings last read it
//! (Settings reads it again when it's old), a font downloaded here on a tap and used at once.
//! Updating or removing a downloaded font is Settings' (Appearance → Extras).

use std::path::PathBuf;
use std::thread;
use ::ui::extras::{self, Catalog, ExtraKind, Pack, Places};
use crate::context::Context;
use crate::view::{Event, EntryId, Hub};

/// The extras' folders, the fonts in the reader's own folder.
fn places(context: &Context) -> Places {
    let mut places = Places::kindle();
    places.fonts = PathBuf::from(&context.settings.reader.font_path);
    places
}

/// The catalog as last read, if any (none when downloads are turned off).
fn catalog(places: &Places) -> Option<Catalog> {
    let url = ::ui::widgets::titos_setting(&["extras", "catalog"])
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| extras::DEFAULT_CATALOG.to_string());
    if url.trim().is_empty() {
        return None;
    }
    extras::cached(places, &url, crate::version::build())
}

/// The catalog's fonts not downloaded yet, nor already among `families` by name.
pub fn offered(context: &Context, families: &[String]) -> Vec<Pack> {
    let places = places(context);
    let Some(catalog) = catalog(&places) else { return Vec::new() };
    let installed = extras::Registry::load(&places);
    catalog.of(ExtraKind::Fonts)
        .filter(|p| installed.get(&p.id).is_none() && !families.iter().any(|f| f.eq_ignore_ascii_case(&p.name)))
        .cloned().collect()
}

/// Downloads font pack `id` on a thread (Wi-Fi turned on for it), then uses the family it
/// brought: the one named as the pack, else the first one new in the folder.
pub fn download(id: &str, hub: &Hub, context: &Context) {
    let places = places(context);
    let Some(catalog) = catalog(&places) else { return };
    let Some(pack) = catalog.get(id).cloned() else { return };
    hub.send(Event::Notify(format!("Downloading {}…", pack.name))).ok();
    let hub = hub.clone();
    thread::spawn(move || {
        let before = crate::document::family_names(&places.fonts);
        ::ui::net::ensure_online(::ui::net::WAIT);
        let msg = match extras::install_with_requires(&places, &catalog.packs, &pack) {
            Ok(_) => {
                crate::document::reload_fonts();
                let after = crate::document::family_names(&places.fonts);
                let family = after.iter().find(|f| f.eq_ignore_ascii_case(&pack.name))
                    .or_else(|| after.iter().find(|f| !before.contains(f))).cloned();
                match family {
                    Some(family) => {
                        hub.send(Event::Select(EntryId::SetFontFamily(family))).ok();
                        format!("{} is ready.", pack.name)
                    },
                    None => format!("{} is downloaded, but holds no font Titos can read.", pack.name),
                }
            },
            Err(e) => format!("{}: {}", pack.name, e),
        };
        hub.send(Event::Notify(msg)).ok();
    });
}
