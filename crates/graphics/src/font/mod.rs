mod harfbuzz_sys;
mod freetype_sys;
mod emoji;

use self::harfbuzz_sys::*;
use self::freetype_sys::*;

use std::str;
use std::ptr;
use std::slice;
use std::ffi::{CString, CStr};
use std::os::unix::ffi::OsStrExt;
use std::fs;
use std::path::Path;
use std::collections::BTreeSet;
use std::rc::Rc;
use fxhash::FxHashMap;
use bitflags::bitflags;
use lazy_static::lazy_static;
use anyhow::{Error, format_err};
use thiserror::Error;
use globset::Glob;
use walkdir::WalkDir;
use crate::color::Color;
use crate::geom::{Point, Vec2};
use crate::framebuffer::Framebuffer;
use crate::device::CURRENT_DEVICE;

// Font sizes in 1/64th of a point
pub const FONT_SIZES: [u32; 3] = [349, 524, 629];

pub const KEYBOARD_FONT_SIZES: [u32; 2] = [337, 843];

pub const DISPLAY_FONT_SIZE: u32 = 2516;

pub const NORMAL_STYLE: Style = Style {
    family: Family::SansSerif,
    variant: Variant::REGULAR,
    size: FONT_SIZES[1],
};

pub const SPECIAL_STYLE: Style = Style {
    family: Family::SansSerif,
    variant: Variant::ITALIC,
    size: FONT_SIZES[1],
};

pub const KBD_CHAR: Style = Style {
    family: Family::Keyboard,
    variant: Variant::REGULAR,
    size: KEYBOARD_FONT_SIZES[1],
};

pub const KBD_LABEL: Style = Style {
    family: Family::Keyboard,
    variant: Variant::REGULAR,
    size: FONT_SIZES[0],
};

pub const DISPLAY_STYLE: Style = Style {
    family: Family::Display,
    variant: Variant::REGULAR,
    size: DISPLAY_FONT_SIZE,
};

lazy_static! {
    pub static ref MD_TITLE: Style = {
        // Compute the ratio between the physical width of the
        // current device and that of the Aura ONE.
        let ratio = (CURRENT_DEVICE.dims.0 as f32 * 300.0) /
                    (CURRENT_DEVICE.dpi as f32 * 1404.0);
        let size = ((FONT_SIZES[2] as f32 * ratio) as u32).clamp(FONT_SIZES[1],
                                                                 FONT_SIZES[2]);
        Style {
            family: Family::Serif,
            variant: Variant::ITALIC,
            size,
        }
    };
}

pub const MD_SIZE: Style = Style {
    family: Family::SansSerif,
    variant: Variant::REGULAR,
    size: FONT_SIZES[0],
};


pub const SLIDER_VALUE: Style = MD_SIZE;

pub struct FontFamily {
    pub regular: Font,
    pub italic: Font,
    pub bold: Font,
    pub bold_italic: Font,
}

pub fn family_names<P: AsRef<Path>>(search_path: P) -> Result<BTreeSet<String>, Error> {
    if !search_path.as_ref().exists() {
        return Err(format_err!("the search path doesn't exist"));
    }

    let opener = FontOpener::new()?;
    let glob = Glob::new("**/*.[ot]tf")?.compile_matcher();

    let mut families = BTreeSet::new();

    for entry in WalkDir::new(search_path.as_ref()).min_depth(1).into_iter()
                         .filter_entry(|e| !is_hidden(e) && !e.path().ends_with(FALLBACK_FONTS_DIR)) {
        if entry.is_err() {
            continue;
        }
        let entry = entry.unwrap();
        let path = entry.path();
        if !glob.is_match(path) {
            continue;
        }
        if let Ok(font) = opener.open(path).map_err(|e| eprintln!("Can't open '{}': {:#}.", path.display(), e)) {
            if let Some(family_name) = font.family_name() {
                families.insert(family_name.to_string());
            } else {
                eprintln!("Can't get the family name of '{}'.", path.display());
            }
        }
    }

    Ok(families)
}

impl FontFamily {
    pub fn from_name<P: AsRef<Path>>(family_name: &str, search_path: P) -> Result<FontFamily, Error> {
        let opener = FontOpener::new()?;
        let glob = Glob::new("**/*.[ot]tf")?.compile_matcher();
        let mut styles = FxHashMap::default();

        for entry in WalkDir::new(search_path.as_ref()).min_depth(1).into_iter()
                             .filter_entry(|e| !is_hidden(e) && !e.path().ends_with(FALLBACK_FONTS_DIR)) {
            if entry.is_err() {
                continue;
            }
            let entry = entry.unwrap();
            let path = entry.path();
            if !glob.is_match(path) {
                continue;
            }
            if let Ok(font) = opener.open(path).map_err(|e| eprintln!("Can't open '{}': {:#}.", path.display(), e)) {
                if font.family_name() == Some(family_name) {
                    styles.insert(font.style_name().map(String::from)
                                      .unwrap_or_else(|| "Regular".to_string()),
                                  path.to_path_buf());
                }
            }
        }

        let regular_path = if styles.len() == 1 {
            styles.values().next().unwrap()
        } else {
            styles.get("Regular")
                  .or_else(|| styles.get("Roman"))
                  .or_else(|| styles.get("Book"))
                  .ok_or_else(|| format_err!("can't find regular style"))?
        };
        let italic_path = styles.get("Italic")
                                .or_else(|| styles.get("Book Italic"))
                                .or_else(|| styles.get("Regular Italic"))
                                .unwrap_or(regular_path);
        let bold_path = styles.get("Bold")
                              .or_else(|| styles.get("Semibold"))
                              .or_else(|| styles.get("SemiBold"))
                              .or_else(|| styles.get("Medium"))
                              .unwrap_or(regular_path);
        let bold_italic_path = styles.get("Bold Italic")
                                     .or_else(|| styles.get("SemiBold Italic"))
                                     .or_else(|| styles.get("Medium Italic"))
                                     .unwrap_or(italic_path);
        Ok(FontFamily {
            regular: opener.open(regular_path)?,
            italic: opener.open(italic_path)?,
            bold: opener.open(bold_path)?,
            bold_italic: opener.open(bold_italic_path)?,
        })
    }
}

/// The UI fonts, each opened the first time it's asked for (`font_from_style`): an app that
/// never shows monospace or the display font never opens them.
pub struct Fonts {
    opener: FontOpener,
    faces: FxHashMap<(Family, Variant), Font>,
    ui: UiFont,
}

/// The system font: what [`Family::SansSerif`] is drawn with, in Titos and every app
/// (`appearance.font` in `titos.toml`, chosen in Settings → Home). Books keep their own.
/// SF Pro and Segoe UI aren't shipped (their licenses don't allow it): they're read from
/// the reading fonts' folder ([`user_fonts_dir`]), where the reader finds them too, and
/// offered only when they're there ([`UiFont::available`]).
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Default)]
pub enum UiFont {
    #[default]
    NotoSans,
    NotoSerif,
    Libertinus,
    SfPro,
    SegoeUi,
}

/// The reading fonts' folder (`/mnt/us/fonts`, `$TITOS_USER_FONTS` in the emulators).
pub fn user_fonts_dir() -> std::path::PathBuf {
    std::env::var_os("TITOS_USER_FONTS").map(Into::into).unwrap_or_else(|| "/mnt/us/fonts".into())
}

impl UiFont {
    pub const ALL: [UiFont; 5] = [UiFont::NotoSans, UiFont::NotoSerif, UiFont::Libertinus, UiFont::SfPro, UiFont::SegoeUi];

    /// Its value in `titos.toml`.
    pub fn key(self) -> &'static str {
        match self {
            UiFont::NotoSans => "noto-sans",
            UiFont::NotoSerif => "noto-serif",
            UiFont::Libertinus => "libertinus-serif",
            UiFont::SfPro => "sf-pro",
            UiFont::SegoeUi => "segoe-ui",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            UiFont::NotoSans => "Noto Sans",
            UiFont::NotoSerif => "Noto Serif",
            UiFont::Libertinus => "Libertinus Serif",
            UiFont::SfPro => "SF Pro",
            UiFont::SegoeUi => "Segoe UI",
        }
    }

    /// The font a value of `titos.toml` names; the default for anything else.
    pub fn from_key(key: &str) -> UiFont {
        UiFont::ALL.into_iter().find(|f| f.key() == key).unwrap_or_default()
    }

    /// Whether it's read from the reading fonts' folder, not shipped.
    pub fn from_user_fonts(self) -> bool {
        matches!(self, UiFont::SfPro | UiFont::SegoeUi)
    }

    /// Whether its files are there.
    pub fn available(self) -> bool {
        [false, true].iter().all(|&italic| [false, true].iter().all(|&bold| self.face(italic, bold).0.exists()))
    }

    /// The file of a style, and its variations.
    fn face(self, italic: bool, bold: bool) -> (std::path::PathBuf, Option<&'static str>) {
        let i = italic as usize + 2 * bold as usize;
        match self {
            UiFont::NotoSans => (["fonts/NotoSans-Regular.ttf", "fonts/NotoSans-Italic.ttf",
                                  "fonts/NotoSans-Bold.ttf", "fonts/NotoSans-BoldItalic.ttf"][i].into(), None),
            UiFont::NotoSerif => (["fonts/NotoSerif-Regular.ttf", "fonts/NotoSerif-Italic.ttf",
                                   "fonts/NotoSerif-Bold.ttf", "fonts/NotoSerif-BoldItalic.ttf"][i].into(), None),
            UiFont::Libertinus => (["fonts/LibertinusSerif-Regular.otf", "fonts/LibertinusSerif-Italic.otf",
                                    "fonts/LibertinusSerif-Bold.otf", "fonts/LibertinusSerif-BoldItalic.otf"][i].into(), None),
            UiFont::SfPro => (user_fonts_dir().join("SF Pro").join(["SF-Pro-Text-Regular.otf", "SF-Pro-Text-RegularItalic.otf",
                              "SF-Pro-Text-Bold.otf", "SF-Pro-Text-BoldItalic.otf"][i]), None),
            // One variable font, upright only, bold through its weight axis.
            UiFont::SegoeUi => (user_fonts_dir().join("Segoe UI").join("SegoeUI-VF.ttf"),
                                Some(if bold { "wght=700" } else { "wght=400" })),
        }
    }
}

// The file of each font, and its variations.
fn font_file(ui: UiFont, family: Family, variant: Variant) -> (std::path::PathBuf, Option<&'static str>) {
    let italic = variant.contains(Variant::ITALIC);
    let bold = variant.contains(Variant::BOLD);
    match family {
        Family::SansSerif => ui.face(italic, bold),
        Family::Serif => (match (bold, italic) {
            (false, false) => "fonts/NotoSerif-Regular.ttf",
            (false, true) => "fonts/NotoSerif-Italic.ttf",
            (true, false) => "fonts/NotoSerif-Bold.ttf",
            (true, true) => "fonts/NotoSerif-BoldItalic.ttf",
        }.into(), None),
        // One variable font, bold through its weight axis.
        Family::Monospace => (if italic { "fonts/SourceCodeVariable-Italic.otf" } else { "fonts/SourceCodeVariable-Roman.otf" }.into(),
                              bold.then_some("wght=600")),
        Family::Keyboard => ("fonts/VarelaRound-Regular.ttf".into(), None),
        Family::Display => ("fonts/Cormorant-Regular.ttf".into(), None),
    }
}

impl Fonts {
    /// Checks that the font files are there and opens the regular sans-serif (the others
    /// are opened when first used), the system font being the default one.
    pub fn load() -> Result<Fonts, Error> {
        Fonts::load_with(UiFont::default())
    }

    /// As [`Fonts::load`], the system font being `ui`; the default one if its files are missing.
    pub fn load_with(ui: UiFont) -> Result<Fonts, Error> {
        let ui = if ui.available() {
            ui
        } else {
            eprintln!("Missing files of the font {}: {} instead.", ui.name(), UiFont::default().name());
            UiFont::default()
        };
        for family in [Family::SansSerif, Family::Serif, Family::Monospace, Family::Keyboard, Family::Display] {
            for variant in [Variant::REGULAR, Variant::ITALIC, Variant::BOLD, Variant::ITALIC | Variant::BOLD] {
                let (path, _) = font_file(ui, family, variant);
                if !path.exists() {
                    return Err(format_err!("missing font {}", path.display()));
                }
            }
        }
        let mut fonts = Fonts { opener: FontOpener::new()?, faces: FxHashMap::default(), ui };
        let key = (Family::SansSerif, Variant::REGULAR);
        let (path, variations) = font_file(ui, key.0, key.1);
        let mut font = fonts.opener.open(path)?;
        if let Some(v) = variations {
            font.set_variations(&[v]);
        }
        fonts.faces.insert(key, font);
        Ok(fonts)
    }

    fn font(&mut self, family: Family, variant: Variant) -> &mut Font {
        let variant = match family {
            Family::Keyboard | Family::Display => Variant::REGULAR,
            _ => variant & (Variant::ITALIC | Variant::BOLD),
        };
        let mut key = (family, variant);
        if !self.faces.contains_key(&key) {
            let (path, variations) = font_file(self.ui, family, variant);
            match self.opener.open(&path) {
                Ok(mut font) => {
                    if let Some(v) = variations {
                        font.set_variations(&[v]);
                    }
                    self.faces.insert(key, font);
                },
                Err(e) => {
                    eprintln!("Can't open {}: {:#}.", path.display(), e);
                    key = (Family::SansSerif, Variant::REGULAR);
                },
            }
        }
        self.faces.get_mut(&key).expect("the regular sans-serif is opened by Fonts::load")
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Variant: u8 {
        const REGULAR = 0;
        const ITALIC = 1;
        const BOLD = 2;
    }
}

#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash)]
pub enum Family {
    SansSerif,
    Serif,
    Monospace,
    Keyboard,
    Display,
}

pub struct Style {
    pub family: Family,
    pub variant: Variant,
    pub size: u32,
}

pub fn font_from_variant(family: &mut FontFamily, variant: Variant) -> &mut Font {
    if variant.contains(Variant::ITALIC | Variant::BOLD) {
        &mut family.bold_italic
    } else if variant.contains(Variant::ITALIC) {
        &mut family.italic
    } else if variant.contains(Variant::BOLD) {
        &mut family.bold
    } else {
        &mut family.regular
    }
}

pub fn font_from_style<'a>(fonts: &'a mut Fonts, style: &Style, dpi: u16) -> &'a mut Font {
    let font = fonts.font(style.family, style.variant);
    font.set_size(style.size, dpi);
    font
}

// Fallback fonts, loaded from files.
// The script to font mapping comes from MuPDF's source/fitz/noto.c.
const FALLBACK_FONTS_DIR: &str = "fonts/fallback";

fn fallback_font_name(script: HbScript) -> &'static str {
    match script {
        HB_SCRIPT_HANGUL |
        HB_SCRIPT_HIRAGANA |
        HB_SCRIPT_KATAKANA |
        HB_SCRIPT_BOPOMOFO |
        HB_SCRIPT_HAN => "DroidSansFallback.ttf",

        HB_SCRIPT_ARABIC => "NotoNaskhArabic-Regular.otf",
        HB_SCRIPT_SYRIAC => "NotoSansSyriac-Regular.otf",
        HB_SCRIPT_MEROITIC_CURSIVE |
        HB_SCRIPT_MEROITIC_HIEROGLYPHS => "NotoSansMeroitic-Regular.otf",

        HB_SCRIPT_ADLAM => "NotoSansAdlam-Regular.otf",
        HB_SCRIPT_AHOM => "NotoSerifAhom-Regular.otf",
        HB_SCRIPT_ANATOLIAN_HIEROGLYPHS => "NotoSansAnatolianHieroglyphs-Regular.otf",
        HB_SCRIPT_ARMENIAN => "NotoSerifArmenian-Regular.otf",
        HB_SCRIPT_AVESTAN => "NotoSansAvestan-Regular.otf",
        HB_SCRIPT_BALINESE => "NotoSerifBalinese-Regular.otf",
        HB_SCRIPT_BAMUM => "NotoSansBamum-Regular.otf",
        HB_SCRIPT_BASSA_VAH => "NotoSansBassaVah-Regular.otf",
        HB_SCRIPT_BATAK => "NotoSansBatak-Regular.otf",
        HB_SCRIPT_BENGALI => "NotoSerifBengali-Regular.otf",
        HB_SCRIPT_BHAIKSUKI => "NotoSansBhaiksuki-Regular.otf",
        HB_SCRIPT_BRAHMI => "NotoSansBrahmi-Regular.otf",
        HB_SCRIPT_BUGINESE => "NotoSansBuginese-Regular.otf",
        HB_SCRIPT_BUHID => "NotoSansBuhid-Regular.otf",
        HB_SCRIPT_CANADIAN_SYLLABICS => "NotoSansCanadianAboriginal-Regular.otf",
        HB_SCRIPT_CARIAN => "NotoSansCarian-Regular.otf",
        HB_SCRIPT_CAUCASIAN_ALBANIAN => "NotoSansCaucasianAlbanian-Regular.otf",
        HB_SCRIPT_CHAKMA => "NotoSansChakma-Regular.otf",
        HB_SCRIPT_CHAM => "NotoSansCham-Regular.otf",
        HB_SCRIPT_CHEROKEE => "NotoSansCherokee-Regular.otf",
        HB_SCRIPT_CHORASMIAN => "NotoSansChorasmian-Regular.otf",
        HB_SCRIPT_COPTIC => "NotoSansCoptic-Regular.otf",
        HB_SCRIPT_CUNEIFORM => "NotoSansCuneiform-Regular.otf",
        HB_SCRIPT_CYPRIOT => "NotoSansCypriot-Regular.otf",
        HB_SCRIPT_CYPRO_MINOAN => "NotoSansCyproMinoan-Regular.otf",
        HB_SCRIPT_DESERET => "NotoSansDeseret-Regular.otf",
        HB_SCRIPT_DEVANAGARI => "NotoSerifDevanagari-Regular.otf",
        HB_SCRIPT_DIVES_AKURU => "NotoSerifDivesAkuru-Regular.otf",
        HB_SCRIPT_DOGRA => "NotoSerifDogra-Regular.otf",
        HB_SCRIPT_DUPLOYAN => "NotoSansDuployan-Regular.otf",
        HB_SCRIPT_EGYPTIAN_HIEROGLYPHS => "NotoSansEgyptianHieroglyphs-Regular.otf",
        HB_SCRIPT_ELBASAN => "NotoSansElbasan-Regular.otf",
        HB_SCRIPT_ELYMAIC => "NotoSansElymaic-Regular.otf",
        HB_SCRIPT_ETHIOPIC => "NotoSerifEthiopic-Regular.otf",
        HB_SCRIPT_GEORGIAN => "NotoSerifGeorgian-Regular.otf",
        HB_SCRIPT_GLAGOLITIC => "NotoSansGlagolitic-Regular.otf",
        HB_SCRIPT_GOTHIC => "NotoSansGothic-Regular.otf",
        HB_SCRIPT_GRANTHA => "NotoSerifGrantha-Regular.otf",
        HB_SCRIPT_GUJARATI => "NotoSerifGujarati-Regular.otf",
        HB_SCRIPT_GUNJALA_GONDI => "NotoSansGunjalaGondi-Regular.otf",
        HB_SCRIPT_GURMUKHI => "NotoSerifGurmukhi-Regular.otf",
        HB_SCRIPT_HANIFI_ROHINGYA => "NotoSansHanifiRohingya-Regular.otf",
        HB_SCRIPT_HANUNOO => "NotoSansHanunoo-Regular.otf",
        HB_SCRIPT_HATRAN => "NotoSansHatran-Regular.otf",
        HB_SCRIPT_HEBREW => "NotoSerifHebrew-Regular.otf",
        HB_SCRIPT_IMPERIAL_ARAMAIC => "NotoSansImperialAramaic-Regular.otf",
        HB_SCRIPT_INSCRIPTIONAL_PAHLAVI => "NotoSansInscriptionalPahlavi-Regular.otf",
        HB_SCRIPT_INSCRIPTIONAL_PARTHIAN => "NotoSansInscriptionalParthian-Regular.otf",
        HB_SCRIPT_JAVANESE => "NotoSansJavanese-Regular.otf",
        HB_SCRIPT_KAITHI => "NotoSansKaithi-Regular.otf",
        HB_SCRIPT_KANNADA => "NotoSerifKannada-Regular.otf",
        HB_SCRIPT_KAWI => "NotoSansKawi-Regular.otf",
        HB_SCRIPT_KAYAH_LI => "NotoSansKayahLi-Regular.otf",
        HB_SCRIPT_KHAROSHTHI => "NotoSansKharoshthi-Regular.otf",
        HB_SCRIPT_KHITAN_SMALL_SCRIPT => "NotoSerifKhitanSmallScript-Regular.otf",
        HB_SCRIPT_KHMER => "NotoSerifKhmer-Regular.otf",
        HB_SCRIPT_KHOJKI => "NotoSerifKhojki-Regular.otf",
        HB_SCRIPT_KHUDAWADI => "NotoSansKhudawadi-Regular.otf",
        HB_SCRIPT_LAO => "NotoSerifLao-Regular.otf",
        HB_SCRIPT_LEPCHA => "NotoSansLepcha-Regular.otf",
        HB_SCRIPT_LIMBU => "NotoSansLimbu-Regular.otf",
        HB_SCRIPT_LINEAR_A => "NotoSansLinearA-Regular.otf",
        HB_SCRIPT_LINEAR_B => "NotoSansLinearB-Regular.otf",
        HB_SCRIPT_LISU => "NotoSansLisu-Regular.otf",
        HB_SCRIPT_LYCIAN => "NotoSansLycian-Regular.otf",
        HB_SCRIPT_LYDIAN => "NotoSansLydian-Regular.otf",
        HB_SCRIPT_MAHAJANI => "NotoSansMahajani-Regular.otf",
        HB_SCRIPT_MAKASAR => "NotoSerifMakasar-Regular.otf",
        HB_SCRIPT_MALAYALAM => "NotoSerifMalayalam-Regular.otf",
        HB_SCRIPT_MANDAIC => "NotoSansMandaic-Regular.otf",
        HB_SCRIPT_MANICHAEAN => "NotoSansManichaean-Regular.otf",
        HB_SCRIPT_MARCHEN => "NotoSansMarchen-Regular.otf",
        HB_SCRIPT_MASARAM_GONDI => "NotoSansMasaramGondi-Regular.otf",
        HB_SCRIPT_MEDEFAIDRIN => "NotoSansMedefaidrin-Regular.otf",
        HB_SCRIPT_MEETEI_MAYEK => "NotoSansMeeteiMayek-Regular.otf",
        HB_SCRIPT_MENDE_KIKAKUI => "NotoSansMendeKikakui-Regular.otf",
        HB_SCRIPT_MIAO => "NotoSansMiao-Regular.otf",
        HB_SCRIPT_MODI => "NotoSansModi-Regular.otf",
        HB_SCRIPT_MONGOLIAN => "NotoSansMongolian-Regular.otf",
        HB_SCRIPT_MRO => "NotoSansMro-Regular.otf",
        HB_SCRIPT_MULTANI => "NotoSansMultani-Regular.otf",
        HB_SCRIPT_MYANMAR => "NotoSerifMyanmar-Regular.otf",
        HB_SCRIPT_NABATAEAN => "NotoSansNabataean-Regular.otf",
        HB_SCRIPT_NAG_MUNDARI => "NotoSansNagMundari-Regular.otf",
        HB_SCRIPT_NANDINAGARI => "NotoSansNandinagari-Regular.otf",
        HB_SCRIPT_NEWA => "NotoSansNewa-Regular.otf",
        HB_SCRIPT_NEW_TAI_LUE => "NotoSansNewTaiLue-Regular.otf",
        HB_SCRIPT_NKO => "NotoSansNKo-Regular.otf",
        HB_SCRIPT_NUSHU => "NotoSansNushu-Regular.otf",
        HB_SCRIPT_NYIAKENG_PUACHUE_HMONG => "NotoSerifNyiakengPuachueHmong-Regular.otf",
        HB_SCRIPT_OGHAM => "NotoSansOgham-Regular.otf",
        HB_SCRIPT_OLD_HUNGARIAN => "NotoSansOldHungarian-Regular.otf",
        HB_SCRIPT_OLD_ITALIC => "NotoSansOldItalic-Regular.otf",
        HB_SCRIPT_OLD_NORTH_ARABIAN => "NotoSansOldNorthArabian-Regular.otf",
        HB_SCRIPT_OLD_PERMIC => "NotoSansOldPermic-Regular.otf",
        HB_SCRIPT_OLD_PERSIAN => "NotoSansOldPersian-Regular.otf",
        HB_SCRIPT_OLD_SOGDIAN => "NotoSansOldSogdian-Regular.otf",
        HB_SCRIPT_OLD_SOUTH_ARABIAN => "NotoSansOldSouthArabian-Regular.otf",
        HB_SCRIPT_OLD_TURKIC => "NotoSansOldTurkic-Regular.otf",
        HB_SCRIPT_OLD_UYGHUR => "NotoSerifOldUyghur-Regular.otf",
        HB_SCRIPT_OL_CHIKI => "NotoSansOlChiki-Regular.otf",
        HB_SCRIPT_ORIYA => "NotoSerifOriya-Regular.otf",
        HB_SCRIPT_OSAGE => "NotoSansOsage-Regular.otf",
        HB_SCRIPT_OSMANYA => "NotoSansOsmanya-Regular.otf",
        HB_SCRIPT_PAHAWH_HMONG => "NotoSansPahawhHmong-Regular.otf",
        HB_SCRIPT_PALMYRENE => "NotoSansPalmyrene-Regular.otf",
        HB_SCRIPT_PAU_CIN_HAU => "NotoSansPauCinHau-Regular.otf",
        HB_SCRIPT_PHAGS_PA => "NotoSansPhagsPa-Regular.otf",
        HB_SCRIPT_PHOENICIAN => "NotoSansPhoenician-Regular.otf",
        HB_SCRIPT_PSALTER_PAHLAVI => "NotoSansPsalterPahlavi-Regular.otf",
        HB_SCRIPT_REJANG => "NotoSansRejang-Regular.otf",
        HB_SCRIPT_RUNIC => "NotoSansRunic-Regular.otf",
        HB_SCRIPT_SAMARITAN => "NotoSansSamaritan-Regular.otf",
        HB_SCRIPT_SAURASHTRA => "NotoSansSaurashtra-Regular.otf",
        HB_SCRIPT_SHARADA => "NotoSansSharada-Regular.otf",
        HB_SCRIPT_SHAVIAN => "NotoSansShavian-Regular.otf",
        HB_SCRIPT_SIDDHAM => "NotoSansSiddham-Regular.otf",
        HB_SCRIPT_SIGNWRITING => "NotoSansSignWriting-Regular.otf",
        HB_SCRIPT_SINHALA => "NotoSerifSinhala-Regular.otf",
        HB_SCRIPT_SOGDIAN => "NotoSansSogdian-Regular.otf",
        HB_SCRIPT_SORA_SOMPENG => "NotoSansSoraSompeng-Regular.otf",
        HB_SCRIPT_SOYOMBO => "NotoSansSoyombo-Regular.otf",
        HB_SCRIPT_SUNDANESE => "NotoSansSundanese-Regular.otf",
        HB_SCRIPT_SYLOTI_NAGRI => "NotoSansSylotiNagri-Regular.otf",
        HB_SCRIPT_TAGALOG => "NotoSansTagalog-Regular.otf",
        HB_SCRIPT_TAGBANWA => "NotoSansTagbanwa-Regular.otf",
        HB_SCRIPT_TAI_LE => "NotoSansTaiLe-Regular.otf",
        HB_SCRIPT_TAI_THAM => "NotoSansTaiTham-Regular.otf",
        HB_SCRIPT_TAI_VIET => "NotoSansTaiViet-Regular.otf",
        HB_SCRIPT_TAKRI => "NotoSansTakri-Regular.otf",
        HB_SCRIPT_TAMIL => "NotoSerifTamil-Regular.otf",
        HB_SCRIPT_TANGSA => "NotoSansTangsa-Regular.otf",
        HB_SCRIPT_TELUGU => "NotoSerifTelugu-Regular.otf",
        HB_SCRIPT_THAANA => "NotoSansThaana-Regular.otf",
        HB_SCRIPT_THAI => "NotoSerifThai-Regular.otf",
        HB_SCRIPT_TIBETAN => "NotoSerifTibetan-Regular.otf",
        HB_SCRIPT_TIFINAGH => "NotoSansTifinagh-Regular.otf",
        HB_SCRIPT_TIRHUTA => "NotoSansTirhuta-Regular.otf",
        HB_SCRIPT_TOTO => "NotoSerifToto-Regular.otf",
        HB_SCRIPT_UGARITIC => "NotoSansUgaritic-Regular.otf",
        HB_SCRIPT_VAI => "NotoSansVai-Regular.otf",
        HB_SCRIPT_VITHKUQI => "NotoSerifVithkuqi-Regular.otf",
        HB_SCRIPT_WANCHO => "NotoSansWancho-Regular.otf",
        HB_SCRIPT_WARANG_CITI => "NotoSansWarangCiti-Regular.otf",
        HB_SCRIPT_YEZIDI => "NotoSerifYezidi-Regular.otf",
        HB_SCRIPT_YI => "NotoSansYi-Regular.otf",
        HB_SCRIPT_ZANABAZAR_SQUARE => "NotoSansZanabazarSquare-Regular.otf",

        HB_SYMBOL_MATHS => "NotoSansMath-Regular.otf",
        HB_SYMBOL_MUSIC => "NotoMusic-Regular.otf",
        HB_SYMBOL_MISC_ONE => "NotoSansSymbols-Regular.otf",
        HB_SCRIPT_BRAILLE | HB_SYMBOL_MISC_TWO => "NotoSansSymbols2-Regular.otf",
        HB_SYMBOL_EMOJI => "NotoEmoji-Regular.ttf",

        _ => "DroidSansFallback.ttf",
    }
}

lazy_static! {
    static ref FALLBACK_FONTS: std::sync::Mutex<FxHashMap<&'static str, Option<&'static [u8]>>> =
        std::sync::Mutex::new(FxHashMap::default());
}

// The font data is loaded on first use and kept for the lifetime of the process.
fn font_data_from_script(script: HbScript) -> Option<&'static [u8]> {
    let name = fallback_font_name(script);
    let mut cache = FALLBACK_FONTS.lock().ok()?;
    *cache.entry(name).or_insert_with(|| {
        let path = Path::new(FALLBACK_FONTS_DIR).join(name);
        fs::read(&path)
            .map_err(|e| eprintln!("Can't load fallback font {}: {:#}.", path.display(), e))
            .ok()
            .map(|data| &*Box::leak(data.into_boxed_slice()))
    })
}

#[inline]
fn script_from_code(code: u32) -> HbScript {
    // Can be updated when the font changes by comparing the expanded output of
    // `ttfdump -t cmap` for each font.
    match code {
        0x2032 ..= 0x2037 |
        0x2057 | 0x20D0 ..= 0x20DC | 0x20E1 | 0x20E5 ..= 0x20EF |
        0x2102 | 0x210A ..= 0x210E | 0x2110 ..= 0x2112 |
        0x2115 | 0x2119 ..= 0x211D |
        0x2124 | 0x2128 | 0x212C | 0x212D | 0x212F ..= 0x2131 |
        0x2133 ..= 0x2138 | 0x213C ..= 0x2140 | 0x2145 ..= 0x2149 |
        0x2190 ..= 0x21AE | 0x21B0 ..= 0x21E5 |
        0x21F1 | 0x21F2 | 0x21F4 ..= 0x22FF | 0x2308 ..= 0x230B |
        0x2310 | 0x2319 | 0x231C ..= 0x2321 | 0x2336 ..= 0x237A |
        0x237C | 0x2395 | 0x239B ..= 0x23B6 | 0x23D0 | 0x23DC ..= 0x23E1 |
        0x2474 | 0x2475 | 0x25AF | 0x25B3 | 0x25B7 | 0x25BD | 0x25C1 |
        0x25CA | 0x25CC | 0x25FB | 0x266D ..= 0x266F |
        0x27C0 ..= 0x27FF | 0x2900 ..= 0x2AFF | 0x2B0E ..= 0x2B11 |
        0x2B30 ..= 0x2B4C | 0x2BFE | 0xFF5B | 0xFF5D | 0x1D400 ..= 0x1D454 |
        0x1D456 ..= 0x1D49C | 0x1D49E | 0x1D49F | 0x1D4A2 | 0x1D4A5 |
        0x1D4A6 | 0x1D4A9 ..= 0x1D4AC | 0x1D4AE ..= 0x1D4B9 |
        0x1D4BB | 0x1D4BD ..= 0x1D4C3 | 0x1D4C5 ..= 0x1D505 | 0x1D507 ..= 0x1D50A |
        0x1D50D ..= 0x1D514 | 0x1D516 ..= 0x1D51C | 0x1D51E ..= 0x1D539 |
        0x1D53B ..= 0x1D53E | 0x1D540 ..= 0x1D544 |
        0x1D546 | 0x1D54A ..= 0x1D550 | 0x1D552 ..= 0x1D6A5 |
        0x1D6A8 ..= 0x1D7CB | 0x1D7CE ..= 0x1D7FF | 0x1EE00 ..= 0x1EE03 |
        0x1EE05 ..= 0x1EE1F | 0x1EE21 | 0x1EE22 | 0x1EE24 | 0x1EE27 |
        0x1EE29 ..= 0x1EE32 | 0x1EE34 ..= 0x1EE37 | 0x1EE39 | 0x1EE3B |
        0x1EE42 | 0x1EE47 | 0x1EE49 | 0x1EE4B | 0x1EE4D ..= 0x1EE4F |
        0x1EE51 | 0x1EE52 | 0x1EE54 | 0x1EE57 | 0x1EE59 | 0x1EE5B | 0x1EE5D |
        0x1EE5F | 0x1EE61 | 0x1EE62 | 0x1EE64 | 0x1EE67 ..= 0x1EE6A |
        0x1EE6C ..= 0x1EE72 | 0x1EE74 ..= 0x1EE77 | 0x1EE79 ..= 0x1EE7C |
        0x1EE7E | 0x1EE80 ..= 0x1EE89 | 0x1EE8B ..= 0x1EE9B | 0x1EEA1 ..= 0x1EEA3 |
        0x1EEA5 ..= 0x1EEA9 | 0x1EEAB ..= 0x1EEBB |
        0x1EEF0 | 0x1EEF1 => HB_SYMBOL_MATHS,

        0x1D000 ..= 0x1D0F5 | 0x1D100 ..= 0x1D126 | 0x1D129 ..= 0x1D1E8 |
        0x1D200 ..= 0x1D245 => HB_SYMBOL_MUSIC,

        0x20DD ..= 0x20E0 | 0x20E2 ..= 0x20E4 |
        0x2160 ..= 0x2183 | 0x2185 ..= 0x2188 |
        0x218A | 0x218B |
        0x2300 ..= 0x230F | 0x2311 ..= 0x2315 |
        0x2317 | 0x2322 |
        0x2323 | 0x2329 | 0x232A | 0x232C ..= 0x2335 |
        0x2380 ..= 0x2394 | 0x2396 ..= 0x239A |
        0x23BE ..= 0x23CD | 0x23D1 ..= 0x23DB |
        0x23E2 ..= 0x23E8 | 0x2460 ..= 0x24FF |
        0x260A ..= 0x260D | 0x2613 | 0x2624 ..= 0x262F |
        0x2638 ..= 0x263B | 0x263D ..= 0x2653 | 0x2669 ..= 0x267E |
        0x2690 ..= 0x269D | 0x26A2 ..= 0x26A9 | 0x26AD ..= 0x26BC |
        0x26CE | 0x26E2 ..= 0x26FF | 0x271D ..= 0x2721 |
        0x2776 ..= 0x2793 | 0x1F100 ..= 0x1F10C |
        0x1F110 ..= 0x1F12F | 0x1F130 ..= 0x1F16C |
        0x1F170 ..= 0x1F190 | 0x1F19B ..= 0x1F1AC |
        0x1F546 ..= 0x1F549 | 0x1F54F | 0x1F610 |
        0x1F700 ..= 0x1F773 => HB_SYMBOL_MISC_ONE,

        0x2022 | 0x21AF | 0x21E6 ..= 0x21F0 |
        0x21F3 | 0x2316 | 0x2318 | 0x231A | 0x231B |
        0x2324 ..= 0x2328 | 0x232B | 0x237B | 0x237D ..= 0x237F |
        0x23CE | 0x23CF | 0x23E9 | 0x23ED ..= 0x23EF |
        0x23F1 ..= 0x23FF | 0x2400 ..= 0x2426 | 0x2440 ..= 0x244A |
        0x25A0 ..= 0x2609 | 0x260E ..= 0x2612 | 0x2614 ..= 0x2623 |
        0x2630 ..= 0x2637 | 0x263C | 0x2654 ..= 0x2668 |
        0x267F ..= 0x268F | 0x269E ..= 0x26A1 | 0x26AA ..= 0x26AC |
        0x26BD ..= 0x26CD | 0x26CF ..= 0x26E1 | 0x2700 ..= 0x2704 |
        0x2706 ..= 0x2709 | 0x270B ..= 0x271C | 0x2722 ..= 0x2727 |
        0x2729 ..= 0x274B | 0x274D | 0x274F ..= 0x2752 | 0x2756 ..= 0x2775 |
        0x2794 | 0x2798 ..= 0x27AF | 0x27B1 ..= 0x27BE | 0x2800 ..= 0x28FF |
        0x2B00 ..= 0x2B0D | 0x2B12 ..= 0x2B2F |
        0x2B4D ..= 0x2B73 | 0x2B76 ..= 0x2B95 | 0x2B97 ..= 0x2BFD | 0x2BFF |
        0x4DC0 ..= 0x4DFF | 0xFFF9 ..= 0xFFFB | 0x10140 ..= 0x1018E |
        0x10190 ..= 0x1019C | 0x101A0 | 0x101D0 ..= 0x101FD |
        0x102E0 ..= 0x102FB | 0x10E60 ..= 0x10E7E | 0x1D2E0 ..= 0x1D2F3 |
        0x1D300 ..= 0x1D356 | 0x1D360 ..= 0x1D378 | 0x1F000 ..= 0x1F02B |
        0x1F030 ..= 0x1F093 | 0x1F0A0 ..= 0x1F0AE | 0x1F0B1 ..= 0x1F0BF |
        0x1F0C1 ..= 0x1F0CF | 0x1F0D1 ..= 0x1F0F5 | 0x1F30D ..= 0x1F30F |
        0x1F315 | 0x1F31C | 0x1F321 ..= 0x1F32C | 0x1F336 | 0x1F378 | 0x1F37D |
        0x1F394 ..= 0x1F39F | 0x1F3A7 | 0x1F3AC ..= 0x1F3AE | 0x1F3C2 |
        0x1F3CB ..= 0x1F3CE | 0x1F3D4 ..= 0x1F3DF |
        0x1F3ED | 0x1F3F1 ..= 0x1F3F3 | 0x1F3F5 ..= 0x1F3F7 | 0x1F408 |
        0x1F415 | 0x1F41F | 0x1F426 | 0x1F43F | 0x1F441 |
        0x1F446 ..= 0x1F449 | 0x1F44C ..= 0x1F44E | 0x1F453 | 0x1F46A |
        0x1F47D | 0x1F4A3 | 0x1F4B0 | 0x1F4B3 | 0x1F4B9 | 0x1F4BB |
        0x1F4BF | 0x1F4C8 ..= 0x1F4CB | 0x1F4DA | 0x1F4DF |
        0x1F4E4 ..= 0x1F4E6 | 0x1F4EA ..= 0x1F4ED |
        0x1F4F9 ..= 0x1F4FB | 0x1F4FD | 0x1F4FE | 0x1F503 |
        0x1F507 ..= 0x1F50A | 0x1F50D | 0x1F512 | 0x1F513 |
        0x1F53E ..= 0x1F545 | 0x1F54A | 0x1F550 ..= 0x1F579 |
        0x1F57B ..= 0x1F594 | 0x1F597 ..= 0x1F5A3 | 0x1F5A5 ..= 0x1F5FA |
        0x1F650 ..= 0x1F67F | 0x1F687 | 0x1F68D | 0x1F691 | 0x1F694 |
        0x1F698 | 0x1F6AD | 0x1F6B2 | 0x1F6B9 | 0x1F6BA | 0x1F6BC |
        0x1F6C6 ..= 0x1F6CB | 0x1F6CD ..= 0x1F6CF | 0x1F6D3 ..= 0x1F6D7 |
        0x1F6E0 ..= 0x1F6EA | 0x1F6F0 ..= 0x1F6F3 | 0x1F6F7 ..= 0x1F6FC |
        0x1F780 ..= 0x1F7D8 | 0x1F7E0 ..= 0x1F7EB | 0x1F800 ..= 0x1F80B |
        0x1F810 ..= 0x1F847 | 0x1F850 ..= 0x1F859 | 0x1F860 ..= 0x1F887 |
        0x1F890 ..= 0x1F8AD | 0x1F8B0 ..= 0x1F8B1 | 0x1F93B | 0x1F946 |
        0x1FA00 ..= 0x1FA53 | 0x1FA60 ..= 0x1FA6D | 0x1FA70 ..= 0x1FA74 |
        0x1FA78 ..= 0x1FA7A | 0x1FA80 ..= 0x1FA86 | 0x1FA90 ..= 0x1FAA8 |
        0x1FAB0 ..= 0x1FAB6 | 0x1FAC0 ..= 0x1FAC2 | 0x1FAD0 ..= 0x1FAD6 |
        0x1FB00 ..= 0x1FBCA | 0x1FBF0 ..= 0x1FBF9 => HB_SYMBOL_MISC_TWO,

        0x2049 | 0x2122 | 0x2139 | 0x23EA ..= 0x23EC | 0x23F0 |
        0x2705 | 0x2708 ..= 0x270C | 0x2728 | 0x274C | 0x274E |
        0x2753 ..= 0x2755 | 0x2795 ..= 0x2797 |
        0x27B0 | 0x27BF | 0x3030 | 0x303D | 0x3297 |
        0x3299 | 0xFEFF | 0x1F191 ..= 0x1F19A | 0x1F1E6 ..= 0x1F1FF |
        0x1F201 | 0x1F202 | 0x1F21A | 0x1F22F | 0x1F232 ..= 0x1F23A |
        0x1F250 | 0x1F251 | 0x1F300 ..= 0x1F320 | 0x1F330 ..= 0x1F335 |
        0x1F337 ..= 0x1F37C | 0x1F380 ..= 0x1F393 | 0x1F3A0 ..= 0x1F3C4 |
        0x1F3C6 ..= 0x1F3CA | 0x1F3E0 ..= 0x1F3F0 | 0x1F400 ..= 0x1F429 |
        0x1F42B ..= 0x1F43E | 0x1F440 | 0x1F442 ..= 0x1F4F7 |
        0x1F4F9 ..= 0x1F4FC | 0x1F500 ..= 0x1F53D | 0x1F5FB ..= 0x1F640 |
        0x1F645 ..= 0x1F64F | 0x1F680 ..= 0x1F697 | 0x1F699 ..= 0x1F6C5 |
        0xFE4E5 ..= 0xFE4EE | 0xFE82C | 0xFE82E ..= 0xFE837 => HB_SYMBOL_EMOJI,

        _ => HB_SCRIPT_UNKNOWN,
    }
}

pub struct FontLibrary(*mut FtLibrary);

pub struct FontOpener(Rc<FontLibrary>);

thread_local! {
    // The HarfBuzz buffer `Font::plan` shapes with (never freed: one per thread).
    static HB_BUFFER: std::cell::Cell<*mut HbBuffer> = const { std::cell::Cell::new(ptr::null_mut()) };
}

pub struct Font {
    lib: Rc<FontLibrary>,
    face: *mut FtFace,
    font: *mut HbFont,
    size: u32,
    dpi: u16,
    // used as truncation mark
    pub ellipsis: RenderPlan,
    // lowercase and uppercase x heights
    pub x_heights: (u32, u32),
    space_codepoint: u32,
    // Titos: rasterized glyphs, by (fallback script or 0, size, dpi, glyph index).
    // FreeType rendered every glyph again on each draw (slow on the Kindle).
    glyphs: FxHashMap<(HbScript, u32, u16, u32), CachedGlyph>,
    // Titos: the ellipsis and x heights of each size used, so switching between two sizes
    // doesn't shape "…" and load two glyphs again every time.
    metrics: FxHashMap<(u32, u16), (RenderPlan, (u32, u32))>,
    // Titos: the fallback faces used (by script), kept rather than made again for each text.
    fallbacks: FxHashMap<HbScript, Fallback>,
}

struct Fallback {
    face: *mut FtFace,
    font: *mut HbFont,
    ppem: u32,
}

struct CachedGlyph {
    left: i32,
    top: i32,
    width: u32,
    rows: u32,
    coverage: Vec<u8>,
}

const MAX_CACHED_GLYPHS: usize = 4096;

lazy_static! {
    /// Gamma stem-darkening lookup table for UI glyph coverage on E-Ink.
    static ref TEXT_ALPHA_LUT: [u8; 256] = {
        let mut lut = [0u8; 256];
        for (i, out) in lut.iter_mut().enumerate() {
            *out = match i {
                0 => 0,
                255 => 255,
                _ => ((i as f32 / 255.0).powf(0.72) * 255.0).round().clamp(0.0, 255.0) as u8,
            };
        }
        lut
    };
}

impl FontOpener {
    pub fn new() -> Result<FontOpener, Error> {
        unsafe {
            let mut lib = ptr::null_mut();
            let ret = FT_Init_FreeType(&mut lib);
            if ret != FT_ERR_OK {
                Err(Error::from(FreetypeError::from(ret)))
            } else {
                Ok(FontOpener(Rc::new(FontLibrary(lib))))
            }
        }
    }

    pub fn open<P: AsRef<Path>>(&self, path: P) -> Result<Font, Error> {
        unsafe {
            let mut face = ptr::null_mut();
            let c_path = CString::new(path.as_ref().as_os_str().as_bytes()).unwrap();
            let ret = FT_New_Face((self.0).0, c_path.as_ptr(), 0, &mut face);
            if ret != FT_ERR_OK {
               return Err(Error::from(FreetypeError::from(ret)));
            }
            let font = ptr::null_mut();
            let ellipsis = RenderPlan::default();
            let x_heights = (0, 0);
            let space_codepoint = FT_Get_Char_Index(face, ' ' as libc::c_ulong);
            Ok(Font { lib: self.0.clone(), face, font,
                      size: 0, dpi: 0, ellipsis, x_heights, space_codepoint,
                      glyphs: FxHashMap::default(), metrics: FxHashMap::default(),
                      fallbacks: FxHashMap::default() })
        }
    }

}

impl Font {
    pub fn family_name(&self) -> Option<&str> {
        unsafe {
            let ptr = (*self.face).family_name;
            if ptr.is_null() {
                return None;
            }
            CStr::from_ptr(ptr).to_str().ok()
        }
    }

    pub fn style_name(&self) -> Option<&str> {
        unsafe {
            let ptr = (*self.face).style_name;
            if ptr.is_null() {
                return None;
            }
            CStr::from_ptr(ptr).to_str().ok()
        }
    }

    pub fn set_size(&mut self, size: u32, dpi: u16) {
        if !self.font.is_null() && self.size == size && self.dpi == dpi {
            return;
        }

        self.size = size;
        self.dpi = dpi;

        unsafe {
            let ret = FT_Set_Char_Size(self.face, size as FtF26Dot6, 0, dpi as libc::c_uint, 0);

            if ret != FT_ERR_OK {
                return;
            }

            if self.font.is_null() {
                self.font = hb_ft_font_create(self.face, ptr::null());
            } else {
                hb_ft_font_changed(self.font);
            }

            if let Some((ellipsis, x_heights)) = self.metrics.get(&(size, dpi)) {
                self.ellipsis = ellipsis.clone();
                self.x_heights = *x_heights;
            } else {
                self.ellipsis = self.plan("…", None, None);
                self.x_heights = (self.height('x'), self.height('X'));
                self.metrics.insert((size, dpi), (self.ellipsis.clone(), self.x_heights));
            }
        }
    }

    // The fallback face for `script` at the current size (made on first use, then kept).
    unsafe fn fallback(&mut self, script: HbScript) -> Option<(*mut FtFace, *mut HbFont)> {
        let ppem = (*(*self.face).size).metrics.x_ppem as u32;
        if !self.fallbacks.contains_key(&script) {
            let font_data = font_data_from_script(script)?;
            let mut face = ptr::null_mut();
            let err = FT_New_Memory_Face((self.lib).0, font_data.as_ptr() as *const FtByte,
                                         font_data.len() as libc::c_long, 0, &mut face);
            // A fallback font FreeType can't read: the glyphs stay missing.
            if err != 0 || face.is_null() {
                return None;
            }
            FT_Set_Pixel_Sizes(face, ppem as libc::c_uint, 0);
            let font = hb_ft_font_create(face, ptr::null());
            self.fallbacks.insert(script, Fallback { face, font, ppem });
        }
        let fb = self.fallbacks.get_mut(&script)?;
        if fb.ppem != ppem {
            FT_Set_Pixel_Sizes(fb.face, ppem as libc::c_uint, 0);
            hb_ft_font_changed(fb.font);
            fb.ppem = ppem;
        }
        Some((fb.face, fb.font))
    }

    pub fn set_variations(&mut self, specs: &[&str]) {
        self.glyphs.clear();
        unsafe {
            let mut varia = ptr::null_mut();
            let ret = FT_Get_MM_Var(self.face, &mut varia);

            if ret != FT_ERR_OK {
                return;
            }

            let axes_count = (*varia).num_axis as usize;
            let mut coords = Vec::with_capacity(axes_count);

            for i in 0..(axes_count as isize) {
                let axis = ((*varia).axis).offset(i);
                coords.push((*axis).def);
            }

            for s in specs {
                // "wght=500": a four-letter tag, a separator, a number.
                let (Some(tn), Some(v)) = (s.as_bytes().get(..4), s.get(5..)) else { continue };
                let tag = tag(tn[0], tn[1], tn[2], tn[3]);
                let value: f32 = v.parse().unwrap_or_default();

                for i in 0..(axes_count as isize) {
                    let axis = ((*varia).axis).offset(i);

                    if (*axis).tag == tag as libc::c_ulong {
                        let scaled_value = ((value * 65536.0) as FtFixed).min((*axis).maximum)
                                                                         .max((*axis).minimum);
                        coords[i as usize] = scaled_value;
                        break;
                    }
                }
            }

            let ret = FT_Set_Var_Design_Coordinates(self.face, coords.len() as libc::c_uint, coords.as_ptr());

            if ret == FT_ERR_OK && !self.font.is_null() {
                hb_ft_font_changed(self.font);
            }

            FT_Done_MM_Var(self.lib.0, varia);
        }
    }

    pub fn set_variations_from_name(&mut self, name: &str) -> bool {
        self.glyphs.clear();
        let mut found = false;

        unsafe {
            let mut varia = ptr::null_mut();
            let ret = FT_Get_MM_Var(self.face, &mut varia);

            if ret != FT_ERR_OK {
                return found;
            }

            let styles_count = (*varia).num_namedstyles as isize;
            let names_count = FT_Get_Sfnt_Name_Count(self.face);
            let mut sfnt_name = FtSfntName::default();

            'outer: for i in 0..styles_count {
                let style = ((*varia).namedstyle).offset(i);
                let strid = (*style).strid as libc::c_ushort;
                for j in 0..names_count {
                    let ret = FT_Get_Sfnt_Name(self.face, j, &mut sfnt_name);

                    if ret != FT_ERR_OK || sfnt_name.name_id != strid {
                        continue;
                    }

                    if sfnt_name.platform_id != TT_PLATFORM_MICROSOFT ||
                       sfnt_name.encoding_id != TT_MS_ID_UNICODE_CS ||
                       sfnt_name.language_id != TT_MS_LANGID_ENGLISH_UNITED_STATES {
                        continue;
                    }

                    let slice = slice::from_raw_parts(sfnt_name.text, sfnt_name.len as usize);
                    // We're assuming ASCII encoded as UTF_16BE
                    let vec_ascii: Vec<u8> = slice.iter().enumerate().filter_map(|x| {
                        if x.0 % 2 == 0 { None } else { Some(*x.1) }
                    }).collect();

                    if let Ok(name_str) = str::from_utf8(&vec_ascii[..]) {
                        if name.eq_ignore_ascii_case(name_str) {
                            found = true;
                            let ret = FT_Set_Var_Design_Coordinates(self.face, (*varia).num_axis, (*style).coords);
                            if ret == FT_ERR_OK && !self.font.is_null() {
                                hb_ft_font_changed(self.font);
                            }
                            break 'outer;
                        }
                    }
                }
            }

            FT_Done_MM_Var(self.lib.0, varia);
        }

        found
    }

    #[inline]
    unsafe fn patch(&mut self, txt: &str, features: &[HbFeature], render_plan: &mut RenderPlan, missing_glyphs: Vec<(usize, usize)>, buf: *mut HbBuffer) {
        let mut drift = 0;
        for (mut start, mut end) in missing_glyphs.into_iter() {
            start = (start as i32 + drift).max(0) as usize;
            end = ((end as i32 + drift).max(0) as usize).min(render_plan.glyphs.len());
            let Some(first) = render_plan.glyphs.get(start) else { continue };
            // A gray emoji: a square of its own, drawn from its image (`render`).
            if let Some(c) = txt.get(first.cluster..).and_then(|s| s.chars().next()).filter(|&c| emoji::has(c)) {
                let ppem = (*(*self.face).size).metrics.x_ppem as u32;
                let (_, advance) = emoji::metrics(ppem);
                let glyph = &mut render_plan.glyphs[start];
                glyph.codepoint = emoji::FLAG | c as u32;
                glyph.advance = pt!(advance, 0);
                glyph.offset = pt!(0, 0);
                render_plan.width += advance;
                render_plan.scripts.insert(start, emoji::GRAY_EMOJI);
                continue;
            }
            hb_buffer_clear_contents(buf);
            let start_index = first.cluster;
            let end_index = render_plan.glyphs.get(end).map(|g| g.cluster)
                                       .unwrap_or_else(|| txt.len());
            // Clusters out of order (shaping reordered the glyphs): no slice to patch.
            let Some(chunk) = txt.get(start_index..end_index).filter(|c| !c.is_empty()) else { continue };
            hb_buffer_add_utf8(buf, chunk.as_ptr() as *const libc::c_char,
                               chunk.len() as libc::c_int, 0, -1);
            hb_buffer_guess_segment_properties(buf);
            let mut script = hb_buffer_get_script(buf);
            if script == HB_SCRIPT_INVALID || script == HB_SCRIPT_UNKNOWN {
                if let Some(c) = chunk.chars().next() {
                    script = script_from_code(u32::from(c));
                }
            }
            let Some((_, font)) = self.fallback(script) else {
                continue;
            };
            hb_shape(font, buf, features.as_ptr(), features.len() as libc::c_uint);
            let len = hb_buffer_get_length(buf) as usize;
            let info = hb_buffer_get_glyph_infos(buf, ptr::null_mut());
            let pos = hb_buffer_get_glyph_positions(buf, ptr::null_mut());
            let mut glyphs = Vec::with_capacity(len);

            for i in 0..len {
                let pos_i = &*pos.add(i);
                let info_i = &*info.add(i);
                render_plan.width += pos_i.x_advance >> 6;
                glyphs.push(GlyphPlan {
                    codepoint: info_i.codepoint,
                    cluster: start_index + info_i.cluster as usize,
                    advance: pt!(pos_i.x_advance >> 6, pos_i.y_advance >> 6),
                    offset: pt!(pos_i.x_offset >> 6, -pos_i.y_offset >> 6),
                });
                render_plan.scripts.insert(start+i, script);
            }

            render_plan.glyphs.splice(start..end, glyphs.into_iter());
            drift += len as i32 - (end - start) as i32;
        }
    }

    pub fn plan<S: AsRef<str>>(&mut self, text: S, max_width: Option<i32>, features: Option<&[String]>) -> RenderPlan {
        unsafe {
            // One buffer per thread, emptied for each text, rather than one made and freed for
            // each (thousands a frame). Taken while shaping: a nested call makes its own.
            let kept = HB_BUFFER.with(|b| b.replace(ptr::null_mut()));
            let buf = if kept.is_null() { hb_buffer_create() } else { hb_buffer_clear_contents(kept); kept };
            hb_buffer_add_utf8(buf, text.as_ref().as_ptr() as *const libc::c_char,
                               text.as_ref().len() as libc::c_int, 0, -1);

            // If the direction is RTL, the clusters are given in reverse order.
            hb_buffer_set_direction(buf, HB_DIRECTION_LTR);
            hb_buffer_guess_segment_properties(buf);

            let features_vec: Vec<HbFeature> = features.map(|ftr|
                ftr.iter().filter_map(|f| {
                    let mut feature = HbFeature::default();
                    let ret = hb_feature_from_string(f.as_ptr() as *const libc::c_char,
                                                     f.len() as libc::c_int,
                                                     &mut feature);
                    if ret == 1 {
                        Some(feature)
                    } else {
                        None
                    }
                }).collect()
            ).unwrap_or_default();

            hb_shape(self.font, buf, features_vec.as_ptr(), features_vec.len() as libc::c_uint);
 
            let len = hb_buffer_get_length(buf) as usize;
            let info = hb_buffer_get_glyph_infos(buf, ptr::null_mut());
            let pos = hb_buffer_get_glyph_positions(buf, ptr::null_mut());
            let mut render_plan = RenderPlan::default();
            let mut missing_glyphs = Vec::new();
            // Where the last gray emoji ends: each is a missing glyph of its own (`patch`).
            let mut gray_end = None;

            for i in 0..len {
                let pos_i = &*pos.add(i);
                let info_i = &*info.add(i);
                let gray = text.as_ref().get(info_i.cluster as usize..)
                               .and_then(|s| s.chars().next()).is_some_and(emoji::has);
                if gray {
                    missing_glyphs.push((i, i+1));
                    gray_end = Some(i+1);
                } else if info_i.codepoint == 0 {
                    if let Some((start, end)) = missing_glyphs.pop() {
                        if i == end && gray_end != Some(end) {
                            missing_glyphs.push((start, end+1));
                        } else {
                            missing_glyphs.push((start, end));
                            missing_glyphs.push((i, i+1));
                        }
                    } else {
                        missing_glyphs.push((i, i+1));
                    }
                } else {
                    render_plan.width += pos_i.x_advance >> 6;
                }
                let glyph = GlyphPlan {
                    codepoint: info_i.codepoint,
                    cluster: info_i.cluster as usize,
                    advance: pt!(pos_i.x_advance >> 6, pos_i.y_advance >> 6),
                    offset: pt!(pos_i.x_offset >> 6, -pos_i.y_offset >> 6),
                };
                render_plan.glyphs.push(glyph);
            }

            self.patch(text.as_ref(), &features_vec, &mut render_plan, missing_glyphs, buf);

            let spare = HB_BUFFER.with(|b| b.replace(buf));
            if !spare.is_null() {
                hb_buffer_destroy(spare);
            }

            if let Some(mw) = max_width {
                self.crop_right(&mut render_plan, mw);
            }

            render_plan
        }
    }

    #[inline]
    pub fn crop_right(&self, render_plan: &mut RenderPlan, max_width: i32) {
        if render_plan.width <= max_width {
            return;
        }

        render_plan.width += self.ellipsis.width;

        while let Some(gp) = render_plan.glyphs.pop() {
            render_plan.width -= gp.advance.x;
            if render_plan.width <= max_width {
                break;
            }
        }

        let len = render_plan.glyphs.len();
        render_plan.scripts.retain(|&k, _| k < len);
        render_plan.glyphs.extend_from_slice(&self.ellipsis.glyphs[..]);
    }

    #[inline]
    pub fn trim_left(&self, render_plan: &mut RenderPlan) {
        if render_plan.glyphs.is_empty() {
            return;
        }

        let mut i = 0;

        while i < render_plan.glyphs.len() && render_plan.glyphs[i].codepoint == self.space_codepoint {
            render_plan.width -= render_plan.glyphs[i].advance.x;
            i += 1;
        }

        render_plan.glyphs.drain(..i);
        render_plan.scripts = render_plan.scripts.iter().filter_map(|(&k, &v)| {
            if k < i {
                None
            } else {
                Some((k - i, v))
            }
        }).collect();
    }

    #[inline]
    pub fn crop_around(&self, render_plan: &mut RenderPlan, index: usize, max_width: i32) -> usize {
        if render_plan.width <= max_width {
            return 0;
        }

        let len = render_plan.glyphs.len();
        // `index` counts characters: with combining marks (decomposed Vietnamese), there are
        // fewer glyphs than that.
        let index = index.min(len);
        let mut width = 0;
        let mut polarity = 0;
        let mut upper_index = index;
        let mut lower_index = index as i32 - 1;

        loop {
            let next_width;
            if upper_index < len && (polarity % 2 == 0 || lower_index < 0) {
                next_width = width + render_plan.glyphs[upper_index].advance.x;
                if next_width > max_width {
                    break;
                } else {
                    width = next_width;
                }
                upper_index += 1;
            } else if lower_index >= 0 && (polarity % 2 == 1 || upper_index == len) {
                next_width = width + render_plan.glyphs[lower_index as usize].advance.x;
                if next_width > max_width {
                    break;
                } else {
                    width = next_width;
                }
                lower_index -= 1;
            } else {
                // Every glyph taken (the plan's width was more than their advances): done.
                break;
            }
            polarity += 1;
        }

        if upper_index < len {
            width += self.ellipsis.width;
            upper_index = upper_index.saturating_sub(1);
            while width > max_width && upper_index > (lower_index.max(0) as usize) {
                width -= render_plan.glyphs[upper_index].advance.x;
                upper_index -= 1;
            }
            render_plan.glyphs.truncate(upper_index + 1);
            render_plan.glyphs.extend_from_slice(&self.ellipsis.glyphs[..]);
        }

        if lower_index >= 0 {
            width += self.ellipsis.width;
            lower_index += 1;
            while width > max_width && (lower_index as usize) < upper_index  {
                width -= render_plan.glyphs[lower_index as usize].advance.x;
                lower_index += 1;
            }
            render_plan.glyphs = self.ellipsis.glyphs.iter()
                                 .chain(render_plan.glyphs[lower_index as usize..].iter()).cloned().collect();
        }

        render_plan.scripts.retain(|&k, _| k >= lower_index.max(0) as usize && k <= upper_index);
        if lower_index > 0 {
            render_plan.scripts = render_plan.scripts.drain()
                                             .map(|(k, v)| (k - lower_index as usize + 1, v)).collect();
        }
        render_plan.width = width;

        if lower_index < 0 {
            0
        } else {
            lower_index as usize
        }
    }

    pub fn cut_point(&self, render_plan: &RenderPlan, max_width: i32) -> (usize, i32) {
        let mut width = render_plan.width;
        let glyphs = &render_plan.glyphs;
        if glyphs.is_empty() {
            return (0, 0);
        }
        let mut i = glyphs.len() - 1;

        width -= glyphs[i].advance.x;

        while i > 0 && width > max_width {
            i -= 1;
            width -= glyphs[i].advance.x;
        }

        let j = i;
        let last_width = width;

        while i > 0 && glyphs[i].codepoint != self.space_codepoint {
            i -= 1;
            width -= glyphs[i].advance.x;
        }

        if i == 0 {
            i = j;
            width = last_width;
        }

        (i, width)
    }

    pub fn render(&mut self, fb: &mut dyn Framebuffer, color: Color, render_plan: &RenderPlan, origin: Point) {
        unsafe {
            let mut pos = origin;

            if self.glyphs.len() > MAX_CACHED_GLYPHS {
                self.glyphs.clear();
            }

            for (index, glyph) in render_plan.glyphs.iter().enumerate() {
                let script = render_plan.scripts.get(&index).copied();
                let key = (script.unwrap_or(0), self.size, self.dpi, glyph.codepoint);

                if script == Some(emoji::GRAY_EMOJI) && !self.glyphs.contains_key(&key) {
                    let ppem = (*(*self.face).size).metrics.x_ppem as u32;
                    let (side, _) = emoji::metrics(ppem);
                    let (top, left) = emoji::bearings(ppem);
                    let coverage = emoji::coverage(glyph.codepoint & !emoji::FLAG, side);
                    let (width, rows) = if coverage.is_some() { (side, side) } else { (0, 0) };
                    self.glyphs.insert(key, CachedGlyph { left, top, width, rows, coverage: coverage.unwrap_or_default() });
                }

                if !self.glyphs.contains_key(&key) {
                    let face = script.and_then(|script| self.fallback(script))
                                     .map_or(self.face, |(face, _)| face);

                    let ret = FT_Load_Glyph(face, glyph.codepoint, FT_LOAD_RENDER | FT_LOAD_TARGET_LIGHT);

                    let glyph_slot = (*face).glyph;
                    let bitmap = &(*glyph_slot).bitmap;
                    // Only 8-bit coverage (FT_PIXEL_MODE_GRAY) has a byte per pixel: a
                    // 1-bit bitmap (a bitmap-only font) has `width` pixels in `width / 8`
                    // bytes, and reading `width` bytes a row would run past its buffer.
                    // A glyph that failed to load would show the slot's previous bitmap.
                    let usable = ret == FT_ERR_OK && bitmap.pixel_mode == FT_PIXEL_MODE_GRAY &&
                                 !bitmap.buffer.is_null() && bitmap.pitch.unsigned_abs() >= bitmap.width.max(0) as u32;
                    let (width, rows) = if usable { (bitmap.width.max(0) as u32, bitmap.rows.max(0) as u32) } else { (0, 0) };
                    let mut coverage = Vec::with_capacity((width * rows) as usize);
                    let lut = &*TEXT_ALPHA_LUT;
                    // A negative pitch: the rows go up from `buffer`, which is still the first.
                    for y in 0..rows as i32 {
                        let row = slice::from_raw_parts(bitmap.buffer.offset(bitmap.pitch as isize * y as isize), width as usize);
                        coverage.extend(row.iter().map(|&b| lut[b as usize]));
                    }
                    self.glyphs.insert(key, CachedGlyph {
                        left: if usable { (*glyph_slot).bitmap_left } else { 0 },
                        top: if usable { (*glyph_slot).bitmap_top } else { 0 },
                        width,
                        rows,
                        coverage,
                    });
                }

                let cached = &self.glyphs[&key];
                let top_left = pos + glyph.offset + pt!(cached.left, -cached.top);
                fb.draw_alpha_mask(&cached.coverage, cached.width, cached.rows, top_left, color);

                pos += glyph.advance;
            }

        }
    }

    pub fn height(&self, c: char) -> u32 {
        unsafe {
            FT_Load_Char(self.face, c as libc::c_ulong, FT_LOAD_DEFAULT);
            let metrics = &((*(*self.face).glyph).metrics);
            (metrics.height >> 6) as u32
        }
    }

    pub fn em(&self) -> u16 {
        unsafe {
            (*(*self.face).size).metrics.x_ppem as u16
        }
    }

    pub fn ascender(&self) -> i32 {
        unsafe {
            (*(*self.face).size).metrics.ascender as i32 / 64
        }
    }

    pub fn descender(&self) -> i32 {
        unsafe {
            (*(*self.face).size).metrics.descender as i32 / 64
        }
    }

    pub fn line_height(&self) -> i32 {
        unsafe {
            (*(*self.face).size).metrics.height as i32 / 64
        }
    }
}

#[derive(Debug, Copy, Clone)]
struct GlyphPlan {
    codepoint: u32,
    cluster: usize,
    offset: Point,
    advance: Point,
}

#[derive(Debug, Clone)]
pub struct RenderPlan {
    pub width: i32,
    scripts: FxHashMap<usize, HbScript>,
    glyphs: Vec<GlyphPlan>,
}

impl Default for RenderPlan {
    fn default() -> RenderPlan {
        RenderPlan {
            width: 0,
            scripts: FxHashMap::default(),
            glyphs: Vec::new(),
        }
    }
}

impl RenderPlan {
    /// Titos: how many glyphs come before the byte `offset` of the text (the cursor's place in
    /// glyphs, for `crop_around`). A letter and its combining marks can be one glyph: counting
    /// characters gives more than there are.
    pub fn glyphs_before(&self, offset: usize) -> usize {
        self.glyphs.iter().take_while(|g| g.cluster < offset).count()
    }

    /// Titos: the byte offset of the text where glyph `index` starts (the text's length past
    /// the last): never inside a letter and its marks.
    pub fn glyph_offset(&self, index: usize, text_len: usize) -> usize {
        self.glyphs.get(index).map_or(text_len, |g| g.cluster)
    }

    /// Titos: the x of each character boundary of `text` (the text this plan was made of):
    /// `chars + 1` values, from 0 to the width. Measures any prefix without shaping again.
    pub fn char_offsets(&self, text: &str) -> Vec<i32> {
        let mut offsets = Vec::with_capacity(text.len() + 1);
        let (mut x, mut g) = (0, 0);
        for b in text.char_indices().map(|(i, _)| i).chain(std::iter::once(text.len())) {
            while g < self.glyphs.len() && self.glyphs[g].cluster < b {
                x += self.glyphs[g].advance.x;
                g += 1;
            }
            offsets.push(x);
        }
        offsets
    }

    pub fn scale(&self, scale: f32) -> RenderPlan {
        let width = (scale * self.width as f32) as i32;
        let scripts = self.scripts.clone();
        let glyphs = self.glyphs.iter().map(|gp| {
            GlyphPlan {
                offset: Point::from(scale * Vec2::from(gp.offset)),
                advance: Point::from(scale * Vec2::from(gp.advance)),
                .. *gp
            }
        }).collect();
        RenderPlan {
            width,
            scripts,
            glyphs,
        }
    }

    pub fn space_out(&mut self, letter_spacing: i32) {
        if letter_spacing == 0 {
            return;
        }

        if let Some((_, start)) = self.glyphs.split_last_mut() {
            let len = start.len() as i32;
            for glyph in start {
                glyph.advance.x += letter_spacing;
            }
            self.width += len * letter_spacing;
        }
    }

    pub fn split_off(&mut self, index: usize, width: i32) -> RenderPlan {
        let mut next_scripts = FxHashMap::default();
        if !self.scripts.is_empty() {
            for i in index..self.glyphs.len() {
                self.scripts.remove_entry(&i)
                    .map(|(k, v)| next_scripts.insert(k - index, v));
            }
        }
        let next_glyphs = self.glyphs.split_off(index);
        let next_width = self.width - width;
        self.width = width;
        RenderPlan {
            width: next_width,
            scripts: next_scripts,
            glyphs: next_glyphs,
        }
    }

    pub fn index_from_advance(&self, advance: i32) -> usize {
        let mut sum = 0;
        let mut index = 0;
        while index < self.glyphs.len() {
            let gad = self.glyph_advance(index);
            sum += gad;
            if sum > advance {
                if sum - advance < advance - sum + gad {
                    index += 1;
                }
                break;
            }
            index += 1;
        }
        index
    }

    pub fn append(&mut self, other: &mut Self) {
        let next_index = self.glyphs.len();
        self.scripts.extend(other.scripts.iter().map(|(k, v)| (next_index + k, *v)));
        self.glyphs.append(&mut other.glyphs);
        self.width += other.width;
    }

    pub fn total_advance(&self, index: usize) -> i32 {
        self.glyphs.iter().take(index).map(|g| g.advance.x).sum()
    }

    #[inline]
    pub fn glyph_advance(&self, index: usize) -> i32 {
        self.glyphs[index].advance.x
    }
}

impl Drop for FontLibrary {
    fn drop(&mut self) {
        unsafe { FT_Done_FreeType(self.0); }
    }
}

impl Drop for Font {
    fn drop(&mut self) {
        unsafe {
            for (_, fb) in self.fallbacks.drain() {
                hb_font_destroy(fb.font);
                FT_Done_Face(fb.face);
            }
            // The HarfBuzz font reads the FreeType face: it goes first.
            if !self.font.is_null() {
                hb_font_destroy(self.font);
            }
            FT_Done_Face(self.face);
        }
    }
}

#[inline]
fn tag(c1: u8, c2: u8, c3: u8, c4: u8) -> u32 {
    ((c1 as u32) << 24) | ((c2 as u32) << 16) | ((c3 as u32) << 8) | c4 as u32
}

#[derive(Error, Debug)]
enum FreetypeError {
    #[error("Unknown error with code {0}.")]
    UnknownError(FtError),

    #[error("Cannot open resource.")]
    CannotOpenResource,

    #[error("Unknown file format.")]
    UnknownFileFormat,

    #[error("Broken file.")]
    InvalidFileFormat,

    #[error("Invalid FreeType version.")]
    InvalidVersion,

    #[error("Module version is too low.")]
    LowerModuleVersion,

    #[error("Invalid argument.")]
    InvalidArgument,

    #[error("Unimplemented feature.")]
    UnimplementedFeature,

    #[error("Broken table.")]
    InvalidTable,

    #[error("Broken offset within table.")]
    InvalidOffset,

    #[error("Array allocation size too large.")]
    ArrayTooLarge,

    #[error("Missing module.")]
    MissingModule,

    #[error("Missing property.")]
    MissingProperty,

    #[error("Invalid glyph index.")]
    InvalidGlyphIndex,

    #[error("Invalid character code.")]
    InvalidCharacterCode,

    #[error("Unsupported glyph image format.")]
    InvalidGlyphFormat,

    #[error("Cannot render this glyph format.")]
    CannotRenderGlyph,

    #[error("Invalid outline.")]
    InvalidOutline,

    #[error("Invalid composite glyph.")]
    InvalidComposite,

    #[error("Too many hints.")]
    TooManyHints,

    #[error("Invalid pixel size.")]
    InvalidPixelSize,

    #[error("Invalid object handle.")]
    InvalidHandle,

    #[error("Invalid library handle.")]
    InvalidLibraryHandle,

    #[error("Invalid module handle.")]
    InvalidDriverHandle,

    #[error("Invalid face handle.")]
    InvalidFaceHandle,

    #[error("Invalid size handle.")]
    InvalidSizeHandle,

    #[error("Invalid glyph slot handle.")]
    InvalidSlotHandle,

    #[error("Invalid charmap handle.")]
    InvalidCharMapHandle,

    #[error("Invalid cache manager handle.")]
    InvalidCacheHandle,

    #[error("Invalid stream handle.")]
    InvalidStreamHandle,

    #[error("Too many modules.")]
    TooManyDrivers,

    #[error("Too many extensions.")]
    TooManyExtensions,

    #[error("Out of memory.")]
    OutOfMemory,

    #[error("Unlisted object.")]
    UnlistedObject,

    #[error("Cannot open stream.")]
    CannotOpenStream,

    #[error("Invalid stream seek.")]
    InvalidStreamSeek,

    #[error("Invalid stream skip.")]
    InvalidStreamSkip,

    #[error("Invalid stream read.")]
    InvalidStreamRead,

    #[error("Invalid stream operation.")]
    InvalidStreamOperation,

    #[error("Invalid frame operation.")]
    InvalidFrameOperation,

    #[error("Nested frame access.")]
    NestedFrameAccess,

    #[error("Invalid frame read.")]
    InvalidFrameRead,

    #[error("Raster uninitialized.")]
    RasterUninitialized,

    #[error("Raster corrupted.")]
    RasterCorrupted,

    #[error("Raster overflow.")]
    RasterOverflow,

    #[error("Negative height while rastering.")]
    RasterNegativeHeight,

    #[error("Too many registered caches.")]
    TooManyCaches,

    #[error("Invalid opcode.")]
    InvalidOpcode,

    #[error("Too few arguments.")]
    TooFewArguments,

    #[error("Stack overflow.")]
    StackOverflow,

    #[error("Code overflow.")]
    CodeOverflow,

    #[error("Bad argument.")]
    BadArgument,

    #[error("Division by zero.")]
    DivideByZero,

    #[error("Invalid reference.")]
    InvalidReference,

    #[error("Found debug opcode.")]
    DebugOpCode,

    #[error("Found ENDF opcode in execution stream.")]
    ENDFInExecStream,

    #[error("Nested DEFS.")]
    NestedDEFS,

    #[error("Invalid code range.")]
    InvalidCodeRange,

    #[error("Execution context too long.")]
    ExecutionTooLong,

    #[error("Too many function definitions.")]
    TooManyFunctionDefs,

    #[error("Too many instruction definitions.")]
    TooManyInstructionDefs,

    #[error("SFNT font table missing.")]
    TableMissing,

    #[error("Horizontal header (hhea) table missing.")]
    HorizHeaderMissing,

    #[error("Locations (loca) table missing.")]
    LocationsMissing,

    #[error("Name table missing.")]
    NameTableMissing,

    #[error("Character map (cmap) table missing.")]
    CMapTableMissing,

    #[error("Horizontal metrics (hmtx) table missing.")]
    HmtxTableMissing,

    #[error("PostScript (post) table missing.")]
    PostTableMissing,

    #[error("Invalid horizontal metrics.")]
    InvalidHorizMetrics,

    #[error("Invalid character map (cmap) format.")]
    InvalidCharMapFormat,

    #[error("Invalid ppem value.")]
    InvalidPPem,

    #[error("Invalid vertical metrics.")]
    InvalidVertMetrics,

    #[error("Could not find context.")]
    CouldNotFindContext,

    #[error("Invalid PostScript (post) table format.")]
    InvalidPostTableFormat,

    #[error("Invalid PostScript (post) table.")]
    InvalidPostTable,

    #[error("Found FDEF or IDEF opcode in glyf bytecode.")]
    DEFInGlyfBytecode,

    #[error("Missing bitmap in strike.")]
    MissingBitmap,

    #[error("Opcode syntax error.")]
    SyntaxError,

    #[error("Argument stack underflow.")]
    StackUnderflow,

    #[error("Ignore.")]
    Ignore,

    #[error("No Unicode glyph name found.")]
    NoUnicodeGlyphName,

    #[error("Glyph too big for hinting.")]
    GlyphTooBig,

    #[error("`STARTFONT' field missing.")]
    MissingStartfontField,

    #[error("`FONT' field missing.")]
    MissingFontField,

    #[error("`SIZE' field missing.")]
    MissingSizeField,

    #[error("`FONTBOUNDINGBOX' field missing.")]
    MissingFontboundingboxField,

    #[error("`CHARS' field missing.")]
    MissingCharsField,

    #[error("`STARTCHAR' field missing.")]
    MissingStartcharField,

    #[error("`ENCODING' field missing.")]
    MissingEncodingField,

    #[error("`BBX' field missing.")]
    MissingBbxField,

    #[error("`BBX' too big.")]
    BbxTooBig,

    #[error("Font header corrupted or missing fields.")]
    CorruptedFontHeader,

    #[error("Font glyphs corrupted or missing fields.")]
    CorruptedFontGlyphs,
}

impl From<FtError> for FreetypeError {
    fn from(code: FtError) -> FreetypeError {
        match code {
            0x01 => FreetypeError::CannotOpenResource,
            0x02 => FreetypeError::UnknownFileFormat,
            0x03 => FreetypeError::InvalidFileFormat,
            0x04 => FreetypeError::InvalidVersion,
            0x05 => FreetypeError::LowerModuleVersion,
            0x06 => FreetypeError::InvalidArgument,
            0x07 => FreetypeError::UnimplementedFeature,
            0x08 => FreetypeError::InvalidTable,
            0x09 => FreetypeError::InvalidOffset,
            0x0A => FreetypeError::ArrayTooLarge,
            0x0B => FreetypeError::MissingModule,
            0x0C => FreetypeError::MissingProperty,
            0x10 => FreetypeError::InvalidGlyphIndex,
            0x11 => FreetypeError::InvalidCharacterCode,
            0x12 => FreetypeError::InvalidGlyphFormat,
            0x13 => FreetypeError::CannotRenderGlyph,
            0x14 => FreetypeError::InvalidOutline,
            0x15 => FreetypeError::InvalidComposite,
            0x16 => FreetypeError::TooManyHints,
            0x17 => FreetypeError::InvalidPixelSize,
            0x20 => FreetypeError::InvalidHandle,
            0x21 => FreetypeError::InvalidLibraryHandle,
            0x22 => FreetypeError::InvalidDriverHandle,
            0x23 => FreetypeError::InvalidFaceHandle,
            0x24 => FreetypeError::InvalidSizeHandle,
            0x25 => FreetypeError::InvalidSlotHandle,
            0x26 => FreetypeError::InvalidCharMapHandle,
            0x27 => FreetypeError::InvalidCacheHandle,
            0x28 => FreetypeError::InvalidStreamHandle,
            0x30 => FreetypeError::TooManyDrivers,
            0x31 => FreetypeError::TooManyExtensions,
            0x40 => FreetypeError::OutOfMemory,
            0x41 => FreetypeError::UnlistedObject,
            0x51 => FreetypeError::CannotOpenStream,
            0x52 => FreetypeError::InvalidStreamSeek,
            0x53 => FreetypeError::InvalidStreamSkip,
            0x54 => FreetypeError::InvalidStreamRead,
            0x55 => FreetypeError::InvalidStreamOperation,
            0x56 => FreetypeError::InvalidFrameOperation,
            0x57 => FreetypeError::NestedFrameAccess,
            0x58 => FreetypeError::InvalidFrameRead,
            0x60 => FreetypeError::RasterUninitialized,
            0x61 => FreetypeError::RasterCorrupted,
            0x62 => FreetypeError::RasterOverflow,
            0x63 => FreetypeError::RasterNegativeHeight,
            0x70 => FreetypeError::TooManyCaches,
            0x80 => FreetypeError::InvalidOpcode,
            0x81 => FreetypeError::TooFewArguments,
            0x82 => FreetypeError::StackOverflow,
            0x83 => FreetypeError::CodeOverflow,
            0x84 => FreetypeError::BadArgument,
            0x85 => FreetypeError::DivideByZero,
            0x86 => FreetypeError::InvalidReference,
            0x87 => FreetypeError::DebugOpCode,
            0x88 => FreetypeError::ENDFInExecStream,
            0x89 => FreetypeError::NestedDEFS,
            0x8A => FreetypeError::InvalidCodeRange,
            0x8B => FreetypeError::ExecutionTooLong,
            0x8C => FreetypeError::TooManyFunctionDefs,
            0x8D => FreetypeError::TooManyInstructionDefs,
            0x8E => FreetypeError::TableMissing,
            0x8F => FreetypeError::HorizHeaderMissing,
            0x90 => FreetypeError::LocationsMissing,
            0x91 => FreetypeError::NameTableMissing,
            0x92 => FreetypeError::CMapTableMissing,
            0x93 => FreetypeError::HmtxTableMissing,
            0x94 => FreetypeError::PostTableMissing,
            0x95 => FreetypeError::InvalidHorizMetrics,
            0x96 => FreetypeError::InvalidCharMapFormat,
            0x97 => FreetypeError::InvalidPPem,
            0x98 => FreetypeError::InvalidVertMetrics,
            0x99 => FreetypeError::CouldNotFindContext,
            0x9A => FreetypeError::InvalidPostTableFormat,
            0x9B => FreetypeError::InvalidPostTable,
            0x9C => FreetypeError::DEFInGlyfBytecode,
            0x9D => FreetypeError::MissingBitmap,
            0xA0 => FreetypeError::SyntaxError,
            0xA1 => FreetypeError::StackUnderflow,
            0xA2 => FreetypeError::Ignore,
            0xA3 => FreetypeError::NoUnicodeGlyphName,
            0xA4 => FreetypeError::GlyphTooBig,
            0xB0 => FreetypeError::MissingStartfontField,
            0xB1 => FreetypeError::MissingFontField,
            0xB2 => FreetypeError::MissingSizeField,
            0xB3 => FreetypeError::MissingFontboundingboxField,
            0xB4 => FreetypeError::MissingCharsField,
            0xB5 => FreetypeError::MissingStartcharField,
            0xB6 => FreetypeError::MissingEncodingField,
            0xB7 => FreetypeError::MissingBbxField,
            0xB8 => FreetypeError::BbxTooBig,
            0xB9 => FreetypeError::CorruptedFontHeader,
            0xBA => FreetypeError::CorruptedFontGlyphs,
            _ => FreetypeError::UnknownError(code),
        }
    }
}

/// A dot file or folder (`.thumbnail-previews`…): skipped when looking for fonts.
fn is_hidden(entry: &walkdir::DirEntry) -> bool {
    entry.file_name().to_str().map_or(false, |s| s.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::TEXT_ALPHA_LUT;

    #[test]
    fn text_alpha_lut_darkens_monotonically() {
        assert_eq!(TEXT_ALPHA_LUT[0], 0);
        assert_eq!(TEXT_ALPHA_LUT[255], 255);
        assert!(TEXT_ALPHA_LUT[128] > 128);
        for i in 1..256 {
            assert!(TEXT_ALPHA_LUT[i] >= TEXT_ALPHA_LUT[i - 1]);
        }
    }

    /// "Việt Nam" with its marks apart (NFD), in a field too narrow for it: the cursor goes by
    /// glyph, a tap lands between letters, never between a letter and its marks, and cropping
    /// around any place in it ends without going past the glyphs.
    #[test]
    fn decomposed_vietnamese_in_a_narrow_field() {
        use super::{Fonts, NORMAL_STYLE, font_from_style};
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        if !std::path::Path::new("fonts").is_dir() {
            std::env::set_current_dir(assets).unwrap();
        }
        let mut fonts = Fonts::load().expect("fonts");
        let font = font_from_style(&mut fonts, &NORMAL_STYLE, 300);
        let text = "Vie\u{0323}\u{0302}t Nam Vie\u{0323}\u{0302}t Nam Vie\u{0323}\u{0302}t Nam";
        let plan = font.plan(text, None, Some(&["-liga".to_string()]));
        let glyphs = plan.glyphs.len();
        assert!(glyphs < text.chars().count(), "{} glyphs for {} chars", glyphs, text.chars().count());
        for (offset, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let index = plan.glyphs_before(offset);
            assert!(index <= glyphs);
            let mut cropped = plan.clone();
            let lower = font.crop_around(&mut cropped, index, plan.width / 3);
            assert!(lower <= index + 1);
        }
        for g in 0..=glyphs {
            let at = plan.glyph_offset(g, text.len());
            assert!(text.is_char_boundary(at));
            // Never followed by a mark: the mark belongs to the glyph before.
            assert!(!text[at..].starts_with(['\u{0323}', '\u{0302}']), "glyph {} at {}", g, at);
        }
    }
}
