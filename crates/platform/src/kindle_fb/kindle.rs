// Kindle framebuffer, Zelda (Oasis 2/3), MediaTek (Paperwhite 12) and Wario (Voyage) EPDCs, adapted
// from Plato's Kobo framebuffer.
use std::ptr;
use std::path::Path;
use std::io;
use std::fs::{OpenOptions, File};
use std::slice;
use std::os::unix::io::AsRawFd;
use std::ops::Drop;
use anyhow::{Error, Context};
use crate::color::Color;
use crate::geom::{Point, Rectangle};
use crate::framebuffer::{Pixmap, UpdateMode, Framebuffer};
use crate::device::{CURRENT_DEVICE, Epdc};
use super::linuxfb_sys::*;
use super::mxcfb_sys::*;
use graphics::framebuffer::transform::*;

impl Into<MxcfbRect> for Rectangle {
    fn into(self) -> MxcfbRect {
        MxcfbRect {
            top: self.min.y as u32,
            left: self.min.x as u32,
            width: self.width(),
            height: self.height(),
        }
    }
}

type SetPixelRgb = fn(&mut KindleFramebuffer, u32, u32, [u8; 3]);
type GetPixelRgb = fn(&KindleFramebuffer, u32, u32) -> [u8; 3];
type AsRgb = fn(&KindleFramebuffer) -> Vec<u8>;

pub struct KindleFramebuffer {
    file: File,
    frame: *mut libc::c_void,
    // Bytes mapped at `frame` (`smem_len` when mapped: `fix_info` is read again on rotation,
    // the mapping stays).
    map_len: usize,
    frame_size: libc::size_t,
    token: u32,
    flags: u32,
    monochrome: bool,
    dithered: bool,
    inverted: bool,
    transform: ColorTransform,
    set_pixel_rgb: SetPixelRgb,
    get_pixel_rgb: GetPixelRgb,
    as_rgb: AsRgb,
    red_index: usize,
    green_index: usize,
    blue_index: usize,
    bytes_per_pixel: u8,
    // The EPDC's driver: which update ioctl (`update`).
    epdc: Epdc,
    // MediaTek and Wario: the last update sent and when, fenced before the next full one
    // (`fence`) if it may still be running.
    pending: Option<(u32, std::time::Instant)>,
    var_info: VarScreenInfo,
    fix_info: FixScreenInfo,
}

impl KindleFramebuffer {
    pub fn new<P: AsRef<Path>>(path: P) -> Result<KindleFramebuffer, Error> {
        let file = OpenOptions::new().read(true)
                                     .write(true)
                                     .open(&path)
                                     .with_context(|| format!("can't open framebuffer device {}", path.as_ref().display()))?;

        let var_info = var_screen_info(&file)?;
        let fix_info = fix_screen_info(&file)?;

        assert_eq!(var_info.bits_per_pixel % 8, 0);

        let bytes_per_pixel = var_info.bits_per_pixel / 8;
        let frame_size = (var_info.yres * fix_info.line_length) as libc::size_t;

        let frame = unsafe {
            libc::mmap(ptr::null_mut(), fix_info.smem_len as usize,
                       libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED,
                       file.as_raw_fd(), 0)
        };

        if frame == libc::MAP_FAILED {
            Err(Error::from(io::Error::last_os_error()).context("can't map memory"))
        } else {
            let (set_pixel_rgb, get_pixel_rgb, as_rgb): (SetPixelRgb, GetPixelRgb, AsRgb) = if var_info.bits_per_pixel > 16 {
                (set_pixel_rgb_32, get_pixel_rgb_32, as_rgb_32)
            } else if var_info.bits_per_pixel > 8 {
                (set_pixel_rgb_16, get_pixel_rgb_16, as_rgb_16)
            } else {
                (set_pixel_rgb_8, get_pixel_rgb_8, as_rgb_8)
            };
            let red_index = if var_info.red.offset > 0 { 2 } else { 0 };
            let map_len = fix_info.smem_len as usize;
            let fb = KindleFramebuffer {
                   file,
                   frame,
                   map_len,
                   frame_size,
                   token: 1,
                   flags: 0,
                   monochrome: false,
                   dithered: false,
                   inverted: false,
                   transform: transform_identity,
                   set_pixel_rgb,
                   get_pixel_rgb,
                   as_rgb,
                   red_index,
                   green_index: 1,
                   blue_index: 2 - red_index,
                   bytes_per_pixel: bytes_per_pixel as u8,
                   epdc: CURRENT_DEVICE.epdc(),
                   pending: None,
                   var_info,
                   fix_info,
               };
            // Every write is relative to `frame`: a visible area outside the mapping would
            // write past it. (`fb` unmaps on drop.)
            fb.check_mapping()?;
            if fb.epdc == Epdc::Mtk {
                fb.disable_auto_reagl();
            }
            Ok(fb)
        }
    }

    // `set_rotation`'s work, leaving `var_info`, `fix_info` and `frame_size` to be put back if
    // it fails.
    fn try_set_rotation(&mut self, n: i8) -> Result<(u32, u32), Error> {
        // What the driver has now, not what was last read from it: another program may have
        // turned the screen since (Titos, while Audiobooks plays behind it).
        let current = var_screen_info(&self.file)?;
        // Already there: nothing to set. Asked for the rotation it had, the loop below
        // wrote the next one and came back, two real mode sets of the EPDC (Audiobooks,
        // at each return to the foreground).
        if current.rotate == n as u32 {
            return self.adopt_geometry(current);
        }
        let read_rotation = current.rotate as i8;

        // On the Aura H₂O, the first ioctl call will succeed but have no effect,
        // if (n - m).abs() % 2 == 1, where m is the previously written value.
        // In order for the call to have an effect, we need to write an intermediate
        // value: (n+1)%4.
        for (i, v) in [n, (n+1)%4, n].iter().enumerate() {
            self.var_info.rotate = *v as u32;

            let result = unsafe {
                write_variable_screen_info(self.file.as_raw_fd(), &self.var_info)
            };

            if let Err(e) = result {
                return Err(Error::from(e)
                                 .context("can't set variable screen info"));
            }

            // If the first call changed the rotation value, we can exit the loop.
            if i == 0 && read_rotation != self.var_info.rotate as i8 {
                break;
            }
        }

        // What the driver took, read back (not what was asked of it).
        let taken = var_screen_info(&self.file)?;
        let size = self.adopt_geometry(taken)?;

        println!("Framebuffer rotation: {} -> {}.", n, self.var_info.rotate);

        Ok(size)
    }

    // Draws from now on with the driver's geometry `var_info`, if it fits what was mapped.
    fn adopt_geometry(&mut self, var_info: VarScreenInfo) -> Result<(u32, u32), Error> {
        let bits = self.var_info.bits_per_pixel;
        self.var_info = var_info;
        if self.var_info.bits_per_pixel != bits {
            return Err(anyhow::format_err!("the framebuffer's depth changed ({} -> {} bits)", bits, self.var_info.bits_per_pixel));
        }
        self.fix_info = fix_screen_info(&self.file)?;
        self.frame_size = (self.var_info.yres as libc::size_t)
            .checked_mul(self.fix_info.line_length as libc::size_t)
            .ok_or_else(|| anyhow::format_err!("the framebuffer's size overflows"))?;
        // The memory mapped in `new` stays: the new geometry must fit in it.
        self.check_mapping()?;

        Ok((self.var_info.xres, self.var_info.yres))
    }

    // The visible area (with its offsets) lies in the mapped memory.
    fn check_mapping(&self) -> Result<(), Error> {
        let v = &self.var_info;
        let end = (v.yoffset as usize + v.yres as usize) * self.fix_info.line_length as usize;
        let row = (v.xoffset as usize + v.xres as usize) * self.bytes_per_pixel as usize;
        if end > self.map_len || row > self.fix_info.line_length as usize {
            return Err(anyhow::format_err!("the framebuffer's visible area ({}x{}+{}+{}, stride {}) is outside its {} mapped bytes",
                                           v.xres, v.yres, v.xoffset, v.yoffset, self.fix_info.line_length, self.map_len));
        }
        Ok(())
    }

    // Byte offset of the pixel (x, y), `None` outside the visible area: the pixel paths
    // get coordinates cast from negative `i32`s.
    #[inline]
    fn pixel_addr(&self, x: u32, y: u32) -> Option<isize> {
        if x >= self.var_info.xres || y >= self.var_info.yres {
            return None;
        }
        Some((self.var_info.xoffset as isize + x as isize) * (self.bytes_per_pixel as isize) +
             (self.var_info.yoffset as isize + y as isize) * (self.fix_info.line_length as isize))
    }

    // The driver's geometry back to the one drawn with, when another process changed it; true
    // if it was changed. Amazon's window manager (awesome), or on the Paperwhite 12 whatever
    // follows its accelerometer, turns fb0 when the Kindle is turned: Titos goes on writing
    // 1272-pixel portrait rows into a 1696-pixel landscape framebuffer, and each row lands 424
    // pixels further than the one above it: four copies of the screen side by side, overlapping
    // (seen on the Paperwhite 12, 2026-12-19). One FBIOGET_VSCREENINFO per update.
    fn restore_geometry(&mut self) -> bool {
        let Ok(now) = var_screen_info(&self.file) else { return false };
        let v = &self.var_info;
        if now.rotate == v.rotate && now.xres == v.xres && now.yres == v.yres &&
           now.xoffset == v.xoffset && now.yoffset == v.yoffset &&
           now.bits_per_pixel == v.bits_per_pixel {
            return false;
        }
        eprintln!("The framebuffer was turned by another process ({}x{}, rotate {} -> {}x{}, rotate {}): putting it back.",
                  v.xres, v.yres, v.rotate, now.xres, now.yres, now.rotate);
        if let Err(e) = unsafe { write_variable_screen_info(self.file.as_raw_fd(), &self.var_info) } {
            eprintln!("Can't put the framebuffer's geometry back: {}.", e);
            return false;
        }
        // Read back: the line length goes with the rotation.
        match (var_screen_info(&self.file), fix_screen_info(&self.file)) {
            (Ok(var_info), Ok(fix_info)) if var_info.xres == self.var_info.xres &&
                                            var_info.yres == self.var_info.yres &&
                                            var_info.bits_per_pixel == self.var_info.bits_per_pixel => {
                let frame_size = var_info.yres as usize * fix_info.line_length as usize;
                let row = (var_info.xoffset as usize + var_info.xres as usize) * self.bytes_per_pixel as usize;
                let end = (var_info.yoffset as usize + var_info.yres as usize) * fix_info.line_length as usize;
                if end > self.map_len || row > fix_info.line_length as usize {
                    eprintln!("The framebuffer's restored geometry is outside its mapping.");
                    return false;
                }
                self.var_info = var_info;
                self.fix_info = fix_info;
                self.frame_size = frame_size;
                true
            },
            _ => {
                eprintln!("The framebuffer didn't take its geometry back.");
                false
            },
        }
    }

    fn as_bytes(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.frame as *const u8, self.frame_size.min(self.map_len)) }
    }
}

impl KindleFramebuffer {
    // Kindle Oasis 3 (Zelda EPDC). Modeled after FBInk's `refresh_kindle_zelda`.
    fn update_kindle_zelda(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error> {
        // The driver refuses a region that isn't wholly on the screen: its visible part.
        let screen = self.visible();
        let Some(rect) = rect.intersection(&screen) else {
            return Err(anyhow::anyhow!("update region {} is off the screen {}", rect, screen));
        };
        let rect = &rect;
        let update_marker = self.token;
        let mut flags = self.flags;
        let monochrome = self.monochrome && mode != UpdateMode::Full;
        let mut dither_mode = EPDC_FLAG_USE_DITHERING_PASSTHROUGH;
        let mut quant_bit = 0;

        // Page turns (`Partial`) are REAGL (GLR16), as in Amazon's reader: REAGL is made to be
        // paired with a FULL update, which doesn't flash but drives every pixel of the region,
        // so the ghosts of the page before are cleared at each turn (with PARTIAL, only the
        // pixels that change are driven, and the ghosting piles up until the next flash).
        // FBInk's and KOReader's `refresh_zelda` do the same; both keep the REAGL flag for
        // GLD16 (REAGLD) only.
        let (update_mode, mut waveform_mode) = match mode {
            UpdateMode::Gui => (UPDATE_MODE_PARTIAL, WAVEFORM_MODE_AUTO),
            UpdateMode::Partial => (UPDATE_MODE_FULL, ZELDA_WAVEFORM_MODE_GLR16),
            UpdateMode::Full => (UPDATE_MODE_FULL, ZELDA_WAVEFORM_MODE_GC16),
            UpdateMode::Fast => (UPDATE_MODE_PARTIAL, ZELDA_WAVEFORM_MODE_A2),
            UpdateMode::FastMono => {
                flags |= EPDC_FLAG_FORCE_MONOCHROME;
                (UPDATE_MODE_PARTIAL, ZELDA_WAVEFORM_MODE_A2)
            },
        };
        // "REAGL all around" (KOReader): the histogram waveforms too.
        let reagl = waveform_mode == ZELDA_WAVEFORM_MODE_GLR16;

        if monochrome && waveform_mode != ZELDA_WAVEFORM_MODE_A2 {
            waveform_mode = ZELDA_WAVEFORM_MODE_DU;
        }

        if self.dithered && (mode == UpdateMode::Partial || mode == UpdateMode::Full) {
            dither_mode = EPDC_FLAG_USE_DITHERING_ORDERED;
            quant_bit = 7;
        }

        // Night mode, as FBInk's `refresh_kindle_zelda`: only GC16 and GLR16 have "Kindle"
        // variants for an inverted screen (GCK16, GLKW16). AUTO stays AUTO (the EPDC picks
        // the waveform, as FBInk leaves it), and DU, A2 have none: DU chosen above for
        // monochrome is right inverted too.
        // GLKW16 is REAGL too: FULL as well (KOReader's `night_is_reagl`, KOA2 and KOA3).
        if self.inverted {
            if waveform_mode == ZELDA_WAVEFORM_MODE_GLR16 {
                waveform_mode = ZELDA_WAVEFORM_MODE_GLKW16;
            } else if waveform_mode == ZELDA_WAVEFORM_MODE_GC16 {
                waveform_mode = ZELDA_WAVEFORM_MODE_GCK16;
            }
        }

        let update_data = MxcfbUpdateDataZelda {
            update_region: (*rect).into(),
            waveform_mode,
            update_mode,
            update_marker,
            temp: TEMP_USE_AMBIENT,
            flags,
            dither_mode,
            quant_bit,
            alt_buffer_data: MxcfbAltBufferData::default(),
            hist_bw_waveform_mode: if reagl { ZELDA_WAVEFORM_MODE_GLR16 } else { ZELDA_WAVEFORM_MODE_DU },
            hist_gray_waveform_mode: if reagl { ZELDA_WAVEFORM_MODE_GLR16 } else { ZELDA_WAVEFORM_MODE_GC16 },
            ts_pxp: 0,
            ts_epdc: 0,
        };

        let result = unsafe {
            send_update_zelda(self.file.as_raw_fd(), &update_data)
        };

        match result {
            Err(e) => Err(Error::from(e).context("can't send framebuffer update")),
            _ => {
                self.token = self.token.wrapping_add(1);
                Ok(update_marker)
            }
        }
    }
}

// A wait for an update longer than this is logged (MediaTek, Wario).
const SLOW_WAIT_MS: u128 = 1500;
// An update sent longer ago than this is done (ui's MAX_UPDATE_DELAY is 1 s): not fenced.
const FENCE: std::time::Duration = std::time::Duration::from_millis(1500);

// The region sent to the MediaTek and Wario drivers: `rect` inside the screen, at least 2 pixels
// each way (`update_kindle_mtk`). None when it's off the screen.
fn clip_region(rect: &Rectangle, screen: &Rectangle) -> Option<Rectangle> {
    let mut r = rect.intersection(screen)?;
    if r.width() < 2 {
        r.max.x = (r.min.x + 2).min(screen.max.x);
        r.min.x = r.max.x - 2;
    }
    if r.height() < 2 {
        r.max.y = (r.min.y + 2).min(screen.max.y);
        r.min.y = r.max.y - 2;
    }
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_regions() {
        let screen = rect![0, 0, 1272, 1696];
        assert_eq!(clip_region(&rect![10, 20, 110, 220], &screen), Some(rect![10, 20, 110, 220]));
        // Clipped to the screen.
        assert_eq!(clip_region(&rect![-5, 1600, 50, 1800], &screen), Some(rect![0, 1600, 50, 1696]));
        // A 1-pixel rule: 2 pixels, also at the screen's edge.
        assert_eq!(clip_region(&rect![0, 100, 1272, 101], &screen), Some(rect![0, 100, 1272, 102]));
        assert_eq!(clip_region(&rect![1271, 0, 1272, 50], &screen), Some(rect![1270, 0, 1272, 50]));
        assert_eq!(clip_region(&rect![2000, 0, 2100, 50], &screen), None);
    }

    #[test]
    fn wario_updates() {
        let inv = EPDC_FLAG_ENABLE_INVERSION;
        // Page turns: REAGL, full; in night mode GL16_INV, partial.
        assert_eq!(wario_update(UpdateMode::Partial, false, false, 0), (UPDATE_MODE_FULL, WARIO_WAVEFORM_MODE_REAGL, 0));
        assert_eq!(wario_update(UpdateMode::Partial, false, true, inv), (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_GL16_INV, inv));
        assert_eq!(wario_update(UpdateMode::Full, false, true, inv), (UPDATE_MODE_FULL, WARIO_WAVEFORM_MODE_GC16, inv));
        assert_eq!(wario_update(UpdateMode::Gui, false, false, 0), (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_GC16_FAST, 0));
        assert_eq!(wario_update(UpdateMode::Fast, false, false, 0), (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_A2, 0));
        assert_eq!(wario_update(UpdateMode::FastMono, false, false, 0), (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_DU, EPDC_FLAG_FORCE_MONOCHROME));
        // Monochrome: DU (never a REAGL full update), FORCE_MONOCHROME.
        assert_eq!(wario_update(UpdateMode::Partial, true, false, 0), (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_DU, EPDC_FLAG_FORCE_MONOCHROME));
        // No Zelda-only flag ever (REAGL 0x8000 is Y4 dithering here).
        for mode in [UpdateMode::Gui, UpdateMode::Partial, UpdateMode::Full, UpdateMode::Fast, UpdateMode::FastMono] {
            for (mono, night) in [(false, false), (true, false), (false, true), (true, true)] {
                let (_, _, flags) = wario_update(mode, mono, night, if night { inv } else { 0 });
                assert_eq!(flags & !(inv | EPDC_FLAG_FORCE_MONOCHROME), 0);
            }
        }
    }

    #[test]
    fn gray_samples_only_when_all_there() {
        assert_eq!(gray_samples(&Pixmap::new(4, 3, 1)).map(|d| d.len()), Some(12));
        assert!(gray_samples(&Pixmap::empty(4, 3, 1)).is_none());
        assert!(gray_samples(&Pixmap::new(4, 3, 3)).is_none());
        let mut short = Pixmap::new(4, 3, 1);
        short.data.truncate(11);
        assert!(gray_samples(&short).is_none());
    }
}

// Seconds since the epoch, for log lines (`date +%s` in the scripts' logs).
fn epoch() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl KindleFramebuffer {
    // The MediaTek driver turns updates into REAGL on its own unless told not to, as
    // KOReader does at startup (`_MTK_ToggleFastMode(true)`).
    fn disable_auto_reagl(&self) {
        let flags = UPDATE_FLAGS_FAST_MODE | UPDATE_FLAGS_MODE_FAST_FLAG;
        if let Err(e) = unsafe { set_update_flags_mtk(self.file.as_raw_fd(), &flags) } {
            eprintln!("Can't set the MTK update flags: {:#}.", e);
        }
    }

    // Kindle Paperwhite 12 (MediaTek hwtcon). Modeled after FBInk's `refresh_kindle_mtk`:
    // the waveforms are the Zelda's, but REAGL needs no flag (the driver ignores
    // EPDC_FLAG_USE_REGAL), and dithering is a flag (the `dither_mode` field is unused).
    //
    // Reviewed against FBInk and KOReader (`refresh_mtk`, `mxc_update`) after the Paperwhite 12
    // froze mid-update (docs/pw12/PORT.md §8). Same struct, waveforms, flags and FAST_MODE; what
    // KOReader does besides, done here too:
    // - regions are clipped to the screen, and those 1 pixel wide or high are made 2 pixels
    //   (KOReader drops them: "they might murder some kernels", koreader#1299; dropped here, a
    //   1-pixel rule would never show);
    // - a flashing (full) update waits for the previous update first, when that one was sent
    //   less than FENCE ago (KOReader waits before REAGL, GC16 and full-screen flashes): the
    //   driver never has a flash queued behind a running update. Older ones are done: no wait
    //   for a marker the driver may have forgotten.
    // Every ioctl that fails is logged with its parameters, and every wait that takes long (see
    // `wait`): the log is what's left to read after a freeze.
    fn update_kindle_mtk(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error> {
        let screen = self.visible();
        let Some(rect) = clip_region(rect, &screen) else {
            return Err(anyhow::anyhow!("update region {} is off the screen {}", rect, screen));
        };
        let rect = &rect;
        let update_marker = self.token;
        let mut flags = self.flags;
        let monochrome = self.monochrome && mode != UpdateMode::Full;

        let (update_mode, mut waveform_mode) = match mode {
            UpdateMode::Gui => (UPDATE_MODE_PARTIAL, WAVEFORM_MODE_AUTO),
            // REAGL is paired with a full update on MTK (FBInk's note).
            UpdateMode::Partial => (UPDATE_MODE_FULL, ZELDA_WAVEFORM_MODE_GLR16),
            UpdateMode::Full => (UPDATE_MODE_FULL, ZELDA_WAVEFORM_MODE_GC16),
            UpdateMode::Fast => (UPDATE_MODE_PARTIAL, ZELDA_WAVEFORM_MODE_A2),
            UpdateMode::FastMono => (UPDATE_MODE_PARTIAL, ZELDA_WAVEFORM_MODE_A2),
        };

        if monochrome && waveform_mode != ZELDA_WAVEFORM_MODE_A2 {
            waveform_mode = ZELDA_WAVEFORM_MODE_DU;
        }

        if waveform_mode == ZELDA_WAVEFORM_MODE_A2 {
            flags |= EPDC_FLAG_FORCE_MONOCHROME;
        }

        if self.dithered && (mode == UpdateMode::Partial || mode == UpdateMode::Full) {
            flags &= !EPDC_FLAG_FORCE_MONOCHROME;
            flags |= MTK_EPDC_FLAG_USE_DITHERING_Y4;
        }

        // Night mode: EPDC_FLAG_ENABLE_INVERSION (in `self.flags`) works on MTK Kindles too
        // (FBInk), with the Eclipse waveforms for an inverted screen, as on the Zelda.
        if self.inverted {
            if waveform_mode == ZELDA_WAVEFORM_MODE_GLR16 {
                waveform_mode = ZELDA_WAVEFORM_MODE_GLKW16;
            } else if waveform_mode == ZELDA_WAVEFORM_MODE_GC16 {
                waveform_mode = ZELDA_WAVEFORM_MODE_GCK16;
            }
        }

        let reagl = waveform_mode == ZELDA_WAVEFORM_MODE_GLR16;
        let update_data = MxcfbUpdateDataMtk {
            update_region: (*rect).into(),
            waveform_mode,
            update_mode,
            update_marker,
            temp: TEMP_USE_AMBIENT,
            flags,
            dither_mode: EPDC_FLAG_USE_DITHERING_PASSTHROUGH,
            quant_bit: 0,
            alt_buffer_data: MxcfbAltBufferData::default(),
            swipe_data: MxcfbSwipeData::default(),
            hist_bw_waveform_mode: if reagl { ZELDA_WAVEFORM_MODE_GLR16 } else { ZELDA_WAVEFORM_MODE_DU },
            hist_gray_waveform_mode: if reagl { ZELDA_WAVEFORM_MODE_GLR16 } else { ZELDA_WAVEFORM_MODE_GC16 },
            ts_pxp: 0,
            ts_epdc: 0,
        };

        if update_mode == UPDATE_MODE_FULL {
            self.fence();
        }

        let result = unsafe {
            send_update_mtk(self.file.as_raw_fd(), &update_data)
        };

        match result {
            Err(e) => {
                eprintln!("{} MXCFB_SEND_UPDATE_MTK failed: {} (region {}, waveform {}, mode {}, flags {:#x}, marker {}).",
                          epoch(), e, rect, waveform_mode, update_mode, flags, update_marker);
                Err(Error::from(e).context("can't send framebuffer update"))
            },
            _ => {
                self.token = self.token.wrapping_add(1);
                self.pending = Some((update_marker, std::time::Instant::now()));
                Ok(update_marker)
            }
        }
    }

    // Before a full update (MediaTek, Wario): waits for the previous update, when it was sent less
    // than FENCE ago (KOReader waits before REAGL, GC16 and full-screen flashes): the driver never
    // has a flash queued behind a running update. Older ones are done: no wait for a marker the
    // driver may have forgotten.
    fn fence(&mut self) {
        if let Some((previous, sent)) = self.pending.take() {
            if sent.elapsed() < FENCE {
                self.wait(previous).ok();
            }
        }
    }

    // Kindle Voyage (i.MX6 "Wario" EPDC, Carta screen). Modeled after KOReader's `refresh_k51` and
    // `mxc_update` for REAGL Kindles (`isREAGL`: PW2, KV, PW3…), FBInk's `refresh_kindle`:
    // - the original `mxcfb_update_data` (72 bytes) and the waveform numbers of before the Zelda;
    // - page turns are REAGL (8), "REAGL all around" (the histogram waveforms too), and REAGL is
    //   a FULL update (it drives every pixel: no ghosts piling up, no flash);
    // - the GUI is GC16_FAST, flashes GC16, fast updates A2 (DU for monochrome: KOReader's "A2
    //   looks terrible on REAGL devices"), FORCE_MONOCHROME with DU;
    // - night mode: EPDC_FLAG_ENABLE_INVERSION (in `self.flags`), page turns GL16_INV (partial:
    //   not REAGL), flashes GC16 (KOReader's `waveform_night`, `waveform_flashnight`);
    // - no hardware dithering (KOReader's `canHWDither` is the Zelda's and the MTK's only);
    // - TEMP_USE_AUTO;
    // - as on the MediaTek: the region clipped to the screen, at least 2 pixels each way (KOReader:
    //   smaller "might murder some kernels"), a full update fenced behind the previous one, and every
    //   failed ioctl and slow wait logged.
    fn update_kindle_wario(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error> {
        let screen = self.visible();
        let Some(rect) = clip_region(rect, &screen) else {
            return Err(anyhow::anyhow!("update region {} is off the screen {}", rect, screen));
        };
        let rect = &rect;
        let update_marker = self.token;
        let monochrome = self.monochrome && mode != UpdateMode::Full;
        let (update_mode, waveform_mode, flags) = wario_update(mode, monochrome, self.inverted, self.flags);
        let reagl = waveform_mode == WARIO_WAVEFORM_MODE_REAGL;
        let update_data = MxcfbUpdateData {
            update_region: (*rect).into(),
            waveform_mode,
            update_mode,
            update_marker,
            hist_bw_waveform_mode: if reagl { WARIO_WAVEFORM_MODE_REAGL } else { WARIO_WAVEFORM_MODE_DU },
            hist_gray_waveform_mode: if reagl {
                WARIO_WAVEFORM_MODE_REAGL
            } else if waveform_mode == WARIO_WAVEFORM_MODE_GC16 {
                WARIO_WAVEFORM_MODE_GC16
            } else {
                WARIO_WAVEFORM_MODE_GC16_FAST
            },
            temp: TEMP_USE_AUTO,
            flags,
            alt_buffer_data: MxcfbAltBufferData::default(),
        };

        if update_mode == UPDATE_MODE_FULL {
            self.fence();
        }

        let result = unsafe {
            send_update_wario(self.file.as_raw_fd(), &update_data)
        };

        match result {
            Err(e) => {
                eprintln!("{} MXCFB_SEND_UPDATE failed: {} (region {}, waveform {}, mode {}, flags {:#x}, marker {}).",
                          epoch(), e, rect, waveform_mode, update_mode, flags, update_marker);
                Err(Error::from(e).context("can't send framebuffer update"))
            },
            _ => {
                self.token = self.token.wrapping_add(1);
                self.pending = Some((update_marker, std::time::Instant::now()));
                Ok(update_marker)
            }
        }
    }
}

// The Voyage's (update mode, waveform, flags) for an update (`update_kindle_wario`). `flags`
// holds EPDC_FLAG_ENABLE_INVERSION in night mode.
fn wario_update(mode: UpdateMode, monochrome: bool, inverted: bool, flags: u32) -> (u32, u32, u32) {
    let mut flags = flags;
    let (mut update_mode, mut waveform_mode) = match mode {
        UpdateMode::Gui => (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_GC16_FAST),
        UpdateMode::Partial => (UPDATE_MODE_FULL, WARIO_WAVEFORM_MODE_REAGL),
        UpdateMode::Full => (UPDATE_MODE_FULL, WARIO_WAVEFORM_MODE_GC16),
        UpdateMode::Fast => (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_A2),
        UpdateMode::FastMono => (UPDATE_MODE_PARTIAL, WARIO_WAVEFORM_MODE_DU),
    };
    if monochrome && waveform_mode != WARIO_WAVEFORM_MODE_A2 {
        waveform_mode = WARIO_WAVEFORM_MODE_DU;
        update_mode = UPDATE_MODE_PARTIAL;
    }
    if inverted && waveform_mode == WARIO_WAVEFORM_MODE_REAGL {
        waveform_mode = WARIO_WAVEFORM_MODE_GL16_INV;
        update_mode = UPDATE_MODE_PARTIAL;
    }
    if waveform_mode == WARIO_WAVEFORM_MODE_DU {
        flags |= EPDC_FLAG_FORCE_MONOCHROME;
    }
    (update_mode, waveform_mode, flags)
}

// Titos: fast paths for the common case (8 bpp, no inversion nor dithering): whole rows
// instead of two indirect calls per pixel. The generic per-pixel loops cost ~80 ns per
// pixel on the Kindle, 0.17 s for a full screen.
impl KindleFramebuffer {
    // `transform` is always the identity here (the EPDC inverts and dithers in
    // hardware). Comparing function pointers isn't reliable in Rust anyway.
    fn is_plain_gray(&self) -> bool {
        self.bytes_per_pixel == 1
    }

    // Byte offset of (x, y), and the visible area, for clipping.
    fn offset(&self, x: i32, y: i32) -> isize {
        (self.var_info.xoffset as isize + x as isize) +
        (self.var_info.yoffset as isize + y as isize) * (self.fix_info.line_length as isize)
    }

    fn visible(&self) -> Rectangle {
        rect![0, 0, self.var_info.xres as i32, self.var_info.yres as i32]
    }

    // Blends `color` over the framebuffer with the coverage given by `alpha(x, y)`.
    fn blend_gray(&mut self, width: u32, height: u32, pt: Point, color: Color, alpha: impl Fn(u32, u32) -> u8) {
        let dest = rect![pt, pt + pt!(width as i32, height as i32)];
        let Some(dest) = dest.intersection(&self.visible()) else { return };
        let c = color.gray() as i32;
        for y in dest.min.y..dest.max.y {
            let addr = self.offset(dest.min.x, y);
            let row = unsafe { slice::from_raw_parts_mut(self.frame.offset(addr) as *mut u8, dest.width() as usize) };
            let my = (y - pt.y) as u32;
            for (i, spot) in row.iter_mut().enumerate() {
                let a = alpha((dest.min.x - pt.x) as u32 + i as u32, my) as i32;
                if a == 0 {
                    continue;
                }
                let bg = *spot as i32;
                *spot = if a == 255 { c as u8 } else { (bg + ((c - bg) * a) / 255) as u8 };
            }
        }
    }

    // Replaces each value of `rect` by `f` of it, row by row.
    fn map_gray_region(&mut self, rect: &Rectangle, f: impl Fn(u8) -> u8) {
        let Some(rect) = rect.intersection(&self.visible()) else { return };
        let width = rect.width() as usize;
        for y in rect.min.y..rect.max.y {
            let addr = self.offset(rect.min.x, y);
            let row = unsafe { slice::from_raw_parts_mut(self.frame.offset(addr) as *mut u8, width) };
            for v in row.iter_mut() {
                *v = f(*v);
            }
        }
    }

    // Copies the gray `frame` of `pixmap` at `pt`.
    fn copy_gray(&mut self, pixmap: &Pixmap, frame: &Rectangle, pt: Point) {
        self.copy_gray_mapped(pixmap, frame, pt, None);
    }

    // Copies the gray `frame` of `pixmap` at `pt`, each value through `lut` if given.
    fn copy_gray_mapped(&mut self, pixmap: &Pixmap, frame: &Rectangle, pt: Point, lut: Option<&[u8; 256]>) {
        let dest = rect![pt, pt + pt!(frame.width() as i32, frame.height() as i32)];
        let Some(dest) = dest.intersection(&self.visible()) else { return };
        let src_x = frame.min.x + dest.min.x - pt.x;
        let src_y = frame.min.y + dest.min.y - pt.y;
        let width = dest.width() as usize;
        for row in 0..dest.height() as i32 {
            let start = ((src_y + row) as usize) * pixmap.width as usize + src_x as usize;
            let Some(src) = pixmap.data.get(start..start + width) else { return };
            let addr = self.offset(dest.min.x, dest.min.y + row);
            match lut {
                None => unsafe {
                    ptr::copy_nonoverlapping(src.as_ptr(), self.frame.offset(addr) as *mut u8, width);
                },
                Some(lut) => {
                    let dst = unsafe { slice::from_raw_parts_mut(self.frame.offset(addr) as *mut u8, width) };
                    for (d, &v) in dst.iter_mut().zip(src) {
                        *d = lut[v as usize];
                    }
                },
            }
        }
    }
}

// The samples of a gray `pixmap` when it has one for each of its pixels: `Pixmap::empty` (the
// reader's placeholder for a page) has none, and indexing past the end aborts the app.
fn gray_samples(pixmap: &Pixmap) -> Option<&[u8]> {
    let len = pixmap.width as usize * pixmap.height as usize;
    (pixmap.samples == 1 && pixmap.data.len() >= len).then_some(&pixmap.data[..])
}

/// The contrast curve (`Framebuffer::draw_framed_pixmap_contrast`) as a table.
fn contrast_lut(exponent: f32, gray: f32) -> [u8; 256] {
    let rem_gray = 255.0 - gray;
    let mut lut = [0u8; 256];
    for (c, out) in lut.iter_mut().enumerate() {
        let c = c as f32;
        *out = if c < gray {
            (gray * (c / gray).powf(exponent)) as u8
        } else if c > gray {
            (gray + rem_gray * ((c - gray) / rem_gray).powf(1.0 / exponent)) as u8
        } else {
            gray as u8
        };
    }
    lut
}

impl Framebuffer for KindleFramebuffer {
    fn draw_rectangle(&mut self, rect: &Rectangle, color: Color) {
        if !self.is_plain_gray() {
            for y in rect.min.y..rect.max.y {
                for x in rect.min.x..rect.max.x {
                    self.set_pixel(x as u32, y as u32, color);
                }
            }
            return;
        }
        let Some(rect) = rect.intersection(&self.visible()) else { return };
        let value = color.gray();
        let width = rect.width() as usize;
        for y in rect.min.y..rect.max.y {
            let addr = self.offset(rect.min.x, y);
            unsafe {
                ptr::write_bytes(self.frame.offset(addr) as *mut u8, value, width);
            }
        }
    }

    fn draw_alpha_mask(&mut self, mask: &[u8], width: u32, height: u32, pt: Point, color: Color) {
        if self.is_plain_gray() && mask.len() >= (width * height) as usize {
            self.blend_gray(width, height, pt, color, |x, y| mask[(y * width + x) as usize]);
            return;
        }
        for y in 0..height {
            for x in 0..width {
                // A mask shorter than its size covers nothing past its end.
                let Some(&a) = mask.get(y as usize * width as usize + x as usize) else { return };
                self.set_blended_pixel((pt.x + x as i32) as u32, (pt.y + y as i32) as u32, color, a as f32 / 255.0);
            }
        }
    }

    // Icons: black on white, drawn in `color`.
    fn draw_blended_pixmap(&mut self, pixmap: &Pixmap, pt: Point, color: Color) {
        if self.is_plain_gray() {
            if let Some(data) = gray_samples(pixmap) {
                let width = pixmap.width;
                self.blend_gray(width, pixmap.height, pt, color, |x, y| 255 - data[(y * width + x) as usize]);
                return;
            }
        }
        // `get_pixel` is white (nothing drawn) where the pixmap has no data.
        for y in 0..pixmap.height {
            for x in 0..pixmap.width {
                let alpha = (255.0 - pixmap.get_pixel(x, y).gray() as f32) / 255.0;
                self.set_blended_pixel(x + pt.x as u32, y + pt.y as u32, color, alpha);
            }
        }
    }

    fn draw_pixmap(&mut self, pixmap: &Pixmap, pt: Point) {
        if self.is_plain_gray() && pixmap.samples == 1 {
            self.copy_gray(pixmap, &rect![0, 0, pixmap.width as i32, pixmap.height as i32], pt);
            return;
        }
        for y in 0..pixmap.height {
            for x in 0..pixmap.width {
                let color = pixmap.get_pixel(x, y);
                self.set_pixel(x + pt.x as u32, y + pt.y as u32, color);
            }
        }
    }

    fn draw_framed_pixmap(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point) {
        if self.is_plain_gray() && pixmap.samples == 1 {
            self.copy_gray(pixmap, rect, pt);
            return;
        }
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let color = pixmap.get_pixel(x as u32, y as u32);
                self.set_pixel((x - rect.min.x + pt.x) as u32, (y - rect.min.y + pt.y) as u32, color);
            }
        }
    }

    fn draw_framed_pixmap_lut(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point, lut: &[u8; 256]) {
        if self.is_plain_gray() && pixmap.samples == 1 {
            self.copy_gray_mapped(pixmap, rect, pt, Some(lut));
            return;
        }
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let color = pixmap.get_pixel(x as u32, y as u32).apply(|c| lut[c as usize]);
                self.set_pixel((x - rect.min.x + pt.x) as u32, (y - rect.min.y + pt.y) as u32, color);
            }
        }
    }

    fn draw_framed_pixmap_contrast(&mut self, pixmap: &Pixmap, rect: &Rectangle, pt: Point, exponent: f32, gray: f32) {
        if (exponent - 1.0).abs() < f32::EPSILON {
            self.draw_framed_pixmap(pixmap, rect, pt);
            return;
        }
        let lut = contrast_lut(exponent, gray);
        self.draw_framed_pixmap_lut(pixmap, rect, pt, &lut);
    }

    fn set_pixel(&mut self, x: u32, y: u32, color: Color) {
        let c = (self.transform)(x, y, color);
        (self.set_pixel_rgb)(self, x, y, c.rgb());
    }

    fn set_blended_pixel(&mut self, x: u32, y: u32, color: Color, alpha: f32) {
        if alpha >= 1.0 {
            self.set_pixel(x, y, color);
            return;
        }
        // Nothing of `color`: the pixel stays (`transform` is the identity), without two
        // calls through the pixel format's functions to read and write it back.
        if alpha <= 0.0 {
            return;
        }
        let background = Color::from_rgb(&(self.get_pixel_rgb)(self, x, y));
        let interp = background.lerp(color, alpha);
        let c = (self.transform)(x, y, interp);
        (self.set_pixel_rgb)(self, x, y, c.rgb());
    }

    fn invert_region(&mut self, rect: &Rectangle) {
        if self.is_plain_gray() {
            self.map_gray_region(rect, |v| 255 - v);
            return;
        }
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let rgb = (self.get_pixel_rgb)(self, x as u32, y as u32);
                let color = [255 - rgb[0], 255 - rgb[1], 255 - rgb[2]];
                (self.set_pixel_rgb)(self, x as u32, y as u32, color);
            }
        }
    }

    fn shift_region(&mut self, rect: &Rectangle, drift: u8) {
        if self.is_plain_gray() {
            self.map_gray_region(rect, |v| v.saturating_sub(drift));
            return;
        }
        for y in rect.min.y..rect.max.y {
            for x in rect.min.x..rect.max.x {
                let rgb = (self.get_pixel_rgb)(self, x as u32, y as u32);
                let color = [rgb[0].saturating_sub(drift), rgb[1].saturating_sub(drift), rgb[2].saturating_sub(drift)];
                (self.set_pixel_rgb)(self, x as u32, y as u32, color);
            }
        }
    }

    // Tell the driver that the screen needs to be redrawn.
    fn update(&mut self, rect: &Rectangle, mode: UpdateMode) -> Result<u32, Error> {
        // Someone else turned the framebuffer: the whole screen, flashed, once it's put back.
        let (rect, mode) = if self.restore_geometry() {
            (self.visible(), UpdateMode::Full)
        } else {
            (*rect, mode)
        };
        match self.epdc {
            Epdc::Zelda => self.update_kindle_zelda(&rect, mode),
            Epdc::Mtk => self.update_kindle_mtk(&rect, mode),
            Epdc::Wario => self.update_kindle_wario(&rect, mode),
        }
    }

    // Wait for a specific update to complete.
    fn wait(&self, token: u32) -> Result<i32, Error> {
        let mut marker_data = MxcfbUpdateMarkerData {
            update_marker: token,
            collision_test: 0,
        };
        let started = std::time::Instant::now();
        let result = unsafe {
            wait_for_update(self.file.as_raw_fd(), &mut marker_data)
        };
        // A flash takes well under a second: longer is the driver struggling, logged (with the
        // time, to line it up with the kernel log) in case the Kindle freezes after it.
        let elapsed = started.elapsed();
        if self.epdc != Epdc::Zelda && (result.is_err() || elapsed.as_millis() >= SLOW_WAIT_MS) {
            eprintln!("{} MXCFB_WAIT_FOR_UPDATE_COMPLETE for marker {}: {} after {} ms.",
                      epoch(), token,
                      result.as_ref().map_or_else(|e| format!("failed ({})", e), |_| "done".to_string()),
                      elapsed.as_millis());
        }
        result.context("can't wait for framebuffer update")
    }

    fn save(&self, path: &str) -> Result<(), Error> {
        let (width, height) = self.dims();
        let file = File::create(path).with_context(|| format!("can't create output file {}", path))?;
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().with_context(|| format!("can't write PNG header for {}", path))?;
        writer.write_image_data(&(self.as_rgb)(self)).with_context(|| format!("can't write PNG data to {}", path))?;
        Ok(())
    }

    #[inline]
    fn rotation(&self) -> i8 {
        self.var_info.rotate as i8
    }

    fn set_rotation(&mut self, n: i8) -> Result<(u32, u32), Error> {
        // The geometry drawn with until the driver's new one is read back and fits: failing
        // half-way, nothing is drawn with a geometry the driver didn't take.
        let saved = (self.var_info.clone(), self.fix_info.clone(), self.frame_size);
        match self.try_set_rotation(n) {
            Ok(size) => Ok(size),
            Err(e) => {
                let (var_info, fix_info, frame_size) = saved;
                // The driver back to the geometry drawn with, if it can be.
                let back = unsafe { write_variable_screen_info(self.file.as_raw_fd(), &var_info) };
                if let Err(e) = back {
                    eprintln!("Can't put the framebuffer's rotation back: {}.", e);
                }
                self.var_info = var_info;
                self.fix_info = fix_info;
                self.frame_size = frame_size;
                Err(e)
            },
        }
    }

    fn set_inverted(&mut self, enable: bool) {
        if self.inverted == enable {
            return;
        }
        self.inverted = enable;
        if enable {
            self.flags |= EPDC_FLAG_ENABLE_INVERSION;
        } else {
            self.flags &= !EPDC_FLAG_ENABLE_INVERSION;
        }
    }

    fn inverted(&self) -> bool {
        self.inverted
    }

    fn set_monochrome(&mut self, enable: bool) {
        self.monochrome = enable;
    }

    fn monochrome(&self) -> bool {
        self.monochrome
    }

    fn set_dithered(&mut self, enable: bool) {
        // The Zelda and MediaTek EPDCs dither in hardware (see `update_kindle_zelda`); the Voyage's
        // can't (`Device::has_hw_dithering`): it stays off, so a book's saved setting doesn't claim
        // a dithering that isn't there.
        let enable = enable && CURRENT_DEVICE.has_hw_dithering();
        if enable == self.dithered {
            return;
        }
        self.dithered = enable;
    }

    fn dithered(&self) -> bool {
        self.dithered
    }

    fn width(&self) -> u32 {
        self.var_info.xres
    }

    fn height(&self) -> u32 {
        self.var_info.yres
    }
}

impl Drop for KindleFramebuffer {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.frame, self.map_len);
        }
    }
}

fn set_pixel_rgb_8(fb: &mut KindleFramebuffer, x: u32, y: u32, rgb: [u8; 3]) {
    let Some(addr) = fb.pixel_addr(x, y) else { return };

    unsafe {
        let spot = fb.frame.offset(addr) as *mut u8;
        // The luma of the color (the same value for a gray).
        *spot = ((rgb[0] as u32 * 54 + rgb[1] as u32 * 183 + rgb[2] as u32 * 19) >> 8) as u8;
    }
}

fn set_pixel_rgb_16(fb: &mut KindleFramebuffer, x: u32, y: u32, rgb: [u8; 3]) {
    let Some(addr) = fb.pixel_addr(x, y) else { return };

    unsafe {
        let spot = fb.frame.offset(addr) as *mut u8;
        *spot.offset(0) = rgb[2] >> 3 | (rgb[1] & 0b0001_1100) << 3;
        *spot.offset(1) = (rgb[0] & 0b1111_1000) | rgb[1] >> 5;
    }
}

fn set_pixel_rgb_32(fb: &mut KindleFramebuffer, x: u32, y: u32, rgb: [u8; 3]) {
    let Some(addr) = fb.pixel_addr(x, y) else { return };

    unsafe {
        let spot = fb.frame.offset(addr) as *mut u8;
        *spot.offset(0) = rgb[fb.red_index];
        *spot.offset(1) = rgb[fb.green_index];
        *spot.offset(2) = rgb[fb.blue_index];
        // *spot.offset(3) = 0xFF;
    }
}

fn get_pixel_rgb_8(fb: &KindleFramebuffer, x: u32, y: u32) -> [u8; 3] {
    let Some(addr) = fb.pixel_addr(x, y) else { return [255, 255, 255] };
    let gray = unsafe { *(fb.frame.offset(addr) as *const u8) };
    [gray, gray, gray]
}

fn get_pixel_rgb_16(fb: &KindleFramebuffer, x: u32, y: u32) -> [u8; 3] {
    let Some(addr) = fb.pixel_addr(x, y) else { return [255, 255, 255] };
    let pair = unsafe {
        let spot = fb.frame.offset(addr) as *mut u8;
        [*spot.offset(0), *spot.offset(1)]
    };
    let red = pair[1] & 0b1111_1000;
    let green = ((pair[1] & 0b0000_0111) << 5) | ((pair[0] & 0b1110_0000) >> 3);
    let blue = (pair[0] & 0b0001_1111) << 3;
    [red, green, blue]
}

fn get_pixel_rgb_32(fb: &KindleFramebuffer, x: u32, y: u32) -> [u8; 3] {
    let Some(addr) = fb.pixel_addr(x, y) else { return [255, 255, 255] };
    unsafe {
        let spot = fb.frame.offset(addr) as *mut u8;
        [*spot.offset(fb.red_index as isize),
         *spot.offset(fb.green_index as isize),
         *spot.offset(fb.blue_index as isize)]
    }
}

fn as_rgb_8(fb: &KindleFramebuffer) -> Vec<u8> {
    let (width, height) = fb.dims();
    let mut rgb888 = Vec::with_capacity((width * height * 3) as usize);
    let rgb8 = fb.as_bytes();
    let virtual_width = fb.fix_info.line_length as usize / fb.bytes_per_pixel as usize;
    for (_, &gray) in rgb8.iter().take(height as usize * virtual_width).enumerate()
                          .filter(|&(i, _)| i % virtual_width < width as usize) {
        rgb888.extend_from_slice(&[gray, gray, gray]);
    }
    rgb888
}

fn as_rgb_16(fb: &KindleFramebuffer) -> Vec<u8> {
    let (width, height) = fb.dims();
    let mut rgb888 = Vec::with_capacity((width * height * 3) as usize);
    let rgb565 = fb.as_bytes();
    let virtual_width = fb.fix_info.line_length as usize / fb.bytes_per_pixel as usize;
    for (_, pair) in rgb565.chunks(2).take(height as usize * virtual_width).enumerate()
                           .filter(|&(i, _)| i % virtual_width < width as usize) {
        let red = pair[1] & 0b1111_1000;
        let green = ((pair[1] & 0b0000_0111) << 5) | ((pair[0] & 0b1110_0000) >> 3);
        let blue = (pair[0] & 0b0001_1111) << 3;
        rgb888.extend_from_slice(&[red, green, blue]);
    }
    rgb888
}

fn as_rgb_32(fb: &KindleFramebuffer) -> Vec<u8> {
    let (width, height) = fb.dims();
    let mut rgb888 = Vec::with_capacity((width * height * 3) as usize);
    let data = fb.as_bytes();
    let virtual_width = fb.fix_info.line_length as usize / fb.bytes_per_pixel as usize;
    for (_, color) in data.chunks(4).take(height as usize * virtual_width).enumerate()
                          .filter(|&(i, _)| i % virtual_width < width as usize) {
        let red = color[fb.red_index];
        let green = color[fb.green_index];
        let blue = color[fb.blue_index];
        rgb888.extend_from_slice(&[red, green, blue]);
    }
    rgb888
}
