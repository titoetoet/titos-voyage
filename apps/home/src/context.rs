use std::collections::VecDeque;
use fxhash::FxHashMap;
use chrono::Local;
use rand_core::SeedableRng;
use rand_xoshiro::Xoroshiro128Plus;
use crate::framebuffer::{Framebuffer, Display};
use crate::document::prepared::PreparedSlot;
use crate::view::ViewId;
use crate::settings::Settings;
use crate::frontlight::Frontlight;
use crate::lightsensor::LightSensor;
use crate::battery::Battery;
use crate::geom::Rectangle;
use crate::library::Library;
use crate::font::Fonts;

const INPUT_HISTORY_SIZE: usize = 32;


pub struct Context {
    pub fb: Box<dyn Framebuffer>,
    pub display: Display,
    pub settings: Settings,
    pub library: Library,
    pub fonts: Fonts,
    pub input_history: FxHashMap<ViewId, VecDeque<String>>,
    pub frontlight: Box<dyn Frontlight>,
    pub battery: Box<dyn Battery>,
    pub lightsensor: Box<dyn LightSensor>,
    pub notification_index: u8,
    pub kb_rect: Rectangle,
    pub rng: Xoroshiro128Plus,
    pub plugged: bool,
    pub online: bool,
    // The book being read, kept laid out (see `document::prepared`).
    pub prepared: PreparedSlot,
}

impl Context {
    pub fn new(fb: Box<dyn Framebuffer>, library: Library,
               settings: Settings, fonts: Fonts, battery: Box<dyn Battery>,
               frontlight: Box<dyn Frontlight>, lightsensor: Box<dyn LightSensor>) -> Context {
        let dims = fb.dims();
        let rotation = fb.rotation();
        let rng = Xoroshiro128Plus::seed_from_u64(Local::now().timestamp_subsec_nanos() as u64);
        Context { fb, display: Display { dims, rotation },
                  library, settings, fonts,
                  input_history: FxHashMap::default(),
                  battery, frontlight, lightsensor, notification_index: 0,
                  kb_rect: Rectangle::default(), rng, plugged: false, online: false,
                  prepared: PreparedSlot::default() }
    }

    pub fn batch_import(&mut self) {
        self.library.import(&self.settings.import);
        let selected_library = self.settings.selected_library;
        for (index, library_settings) in self.settings.libraries.iter().enumerate() {
            if index == selected_library {
                continue;
            }
            if let Ok(mut library) = Library::new(&library_settings.path, library_settings.mode)
                                             .map_err(|e| eprintln!("{:#?}", e)) {
                library.import(&self.settings.import);
                library.flush();
            }
        }
    }

    pub fn record_input(&mut self, text: &str, id: ViewId) {
        if text.is_empty() {
            return;
        }

        let history = self.input_history.entry(id)
                          .or_insert_with(VecDeque::new);

        if history.front().map(String::as_str) != Some(text) {
            history.push_front(text.to_string());
        }

        if history.len() > INPUT_HISTORY_SIZE {
            history.pop_back();
        }
    }

    pub fn set_frontlight(&mut self, enable: bool) {
        self.settings.frontlight = enable;

        if enable {
            let levels = self.settings.frontlight_levels;
            self.frontlight.set_warmth(levels.warmth);
            self.frontlight.set_intensity(levels.intensity);
        } else {
            self.settings.frontlight_levels = self.frontlight.levels();
            self.frontlight.set_intensity(0.0);
            self.frontlight.set_warmth(0.0);
        }
    }

    /// A brightness set by hand (a slider, an edge swipe): from 0 the light comes on as the
    /// light button turns it on, with the warmth it had (which the warmth schedule checks),
    /// and to 0 it goes off as the button turns it off, keeping its levels for later.
    pub fn set_brightness(&mut self, percent: f32) {
        if percent > 0.0 {
            if !self.settings.frontlight {
                self.settings.frontlight = true;
                self.frontlight.set_warmth(self.settings.frontlight_levels.warmth);
            }
            self.frontlight.set_intensity(percent);
        } else if self.settings.frontlight {
            self.set_frontlight(false);
        } else {
            self.frontlight.set_intensity(0.0);
        }
    }
}


