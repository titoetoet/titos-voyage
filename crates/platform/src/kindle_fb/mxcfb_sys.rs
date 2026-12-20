#![allow(unused)]
// EPDC ioctls for the Kindle Zelda platform (i.MX7: Oasis 2, Oasis 3), the MediaTek "hwtcon" one
// (Paperwhite 12, as the Paperwhite 5, Scribe…) and the older i.MX6 "Wario" one (Voyage, as the
// Paperwhite 2 and 3). The three send-update ioctls share the request number, but not the struct:
// the size is part of the ioctl number, so a driver given another platform's struct refuses the
// ioctl (ENOTTY/EINVAL) instead of reading it wrong. The struct sizes are tested below.
// Reference: FBInk, `eink/mxcfb-kindle.h` and `eink/mtk-kindle.h`.

use std::mem;
use nix::{ioctl_write_ptr, ioctl_readwrite};

const MAGIC: u8 = b'F';

ioctl_write_ptr!(send_update_zelda, MAGIC, 0x2E, MxcfbUpdateDataZelda);
ioctl_readwrite!(wait_for_update, MAGIC, 0x2F, MxcfbUpdateMarkerData);
// MediaTek: same request number, but the struct (so the ioctl) is larger. The wait is the
// same as on the Zelda (FBInk's `wait_for_complete_kindle`).
ioctl_write_ptr!(send_update_mtk, MAGIC, 0x2E, MxcfbUpdateDataMtk);
ioctl_write_ptr!(set_update_flags_mtk, MAGIC, 0x3B, u32);
// Wario (Voyage): the original `mxcfb_update_data` (FBInk's `refresh_kindle`, KOReader's
// `refresh_k51`). The wait is the same as on the Zelda (Carta screens: `mxcfb_update_marker_data`).
ioctl_write_ptr!(send_update_wario, MAGIC, 0x2E, MxcfbUpdateData);

#[repr(C)]
#[derive(Clone, Debug)]
pub struct MxcfbRect {
    pub top: u32,
    pub left: u32,
    pub width: u32,
    pub height: u32,
}

impl Default for MxcfbRect {
    fn default() -> Self {
        unsafe { mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct MxcfbUpdateMarkerData {
    pub update_marker: u32,
    pub collision_test: u32,
}

#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct MxcfbAltBufferData {
    pub phys_addr: u32,
    pub width: u32,
    pub height: u32,
    pub alt_update_region: MxcfbRect,
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct MxcfbUpdateDataZelda {
    pub update_region: MxcfbRect,
    pub waveform_mode: u32,
    pub update_mode: u32,
    pub update_marker: u32,
    pub temp: libc::c_int,
    pub flags: libc::c_uint,
    pub dither_mode: libc::c_int,
    pub quant_bit: libc::c_int,
    pub alt_buffer_data: MxcfbAltBufferData,
    pub hist_bw_waveform_mode: u32,
    pub hist_gray_waveform_mode: u32,
    pub ts_pxp: u32,
    pub ts_epdc: u32,
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct MxcfbUpdateData {
    pub update_region: MxcfbRect,
    pub waveform_mode: u32,
    pub update_mode: u32,
    pub update_marker: u32,
    pub hist_bw_waveform_mode: u32,
    pub hist_gray_waveform_mode: u32,
    pub temp: libc::c_int,
    pub flags: libc::c_uint,
    pub alt_buffer_data: MxcfbAltBufferData,
}

// The Zelda struct with the swipe animation's data after `alt_buffer_data`.
#[repr(C)]
#[derive(Clone, Debug, Default)]
pub struct MxcfbSwipeData {
    pub direction: u32,
    pub steps: u32,
}

#[repr(C)]
#[derive(Clone, Debug)]
pub struct MxcfbUpdateDataMtk {
    pub update_region: MxcfbRect,
    pub waveform_mode: u32,
    pub update_mode: u32,
    pub update_marker: u32,
    pub temp: libc::c_int,
    pub flags: libc::c_uint,
    pub dither_mode: libc::c_int,
    pub quant_bit: libc::c_int,
    pub alt_buffer_data: MxcfbAltBufferData,
    pub swipe_data: MxcfbSwipeData,
    pub hist_bw_waveform_mode: u32,
    pub hist_gray_waveform_mode: u32,
    pub ts_pxp: u32,
    pub ts_epdc: u32,
}

// MXCFB_SET_UPDATE_FLAGS_MTK: `UPDATE_FLAGS_FAST_MODE` must always be set; with
// `UPDATE_FLAGS_MODE_FAST_FLAG` the driver stops promoting updates to REAGL on its own
// (KOReader's `_MTK_ToggleFastMode(true)`, FBInk's `fbink_mtk_toggle_auto_reagl(false)`).
pub const UPDATE_FLAGS_FAST_MODE: u32 = 0x80 << 24;
pub const UPDATE_FLAGS_MODE_FAST_FLAG: u32 = 1;

pub const MTK_EPDC_FLAG_USE_DITHERING_Y4: libc::c_uint = 0x4000;

pub const WAVEFORM_MODE_AUTO: u32 = 0x101;

pub const ZELDA_WAVEFORM_MODE_DU: u32     = 1;
pub const ZELDA_WAVEFORM_MODE_GC16: u32   = 2;
pub const ZELDA_WAVEFORM_MODE_GL16: u32   = 3;
pub const ZELDA_WAVEFORM_MODE_GLR16: u32  = 4;
pub const ZELDA_WAVEFORM_MODE_GLD16: u32  = 5;
pub const ZELDA_WAVEFORM_MODE_A2: u32     = 6;
pub const ZELDA_WAVEFORM_MODE_GCK16: u32  = 8;
pub const ZELDA_WAVEFORM_MODE_GLKW16: u32 = 9;

// Wario (Voyage): the waveform numbers before the Zelda renumbered them (FBInk's mxcfb-kindle.h).
pub const WARIO_WAVEFORM_MODE_DU: u32        = 0x1;
pub const WARIO_WAVEFORM_MODE_GC16: u32      = 0x2;
pub const WARIO_WAVEFORM_MODE_GC16_FAST: u32 = 0x3;
pub const WARIO_WAVEFORM_MODE_A2: u32        = 0x4;
pub const WARIO_WAVEFORM_MODE_REAGL: u32     = 0x8;
pub const WARIO_WAVEFORM_MODE_GL16_INV: u32  = 0xB;

pub const UPDATE_MODE_PARTIAL: u32 = 0x0;
pub const UPDATE_MODE_FULL: u32    = 0x1;

pub const TEMP_USE_AMBIENT: libc::c_int = 0x1000;
// Wario: TEMP_USE_AUTO (KOReader's `refresh_k51`).
pub const TEMP_USE_AUTO: libc::c_int = 0x1001;

pub const EPDC_FLAG_ENABLE_INVERSION: libc::c_uint = 0x01;
pub const EPDC_FLAG_FORCE_MONOCHROME: libc::c_uint = 0x02;
pub const ZELDA_EPDC_FLAG_USE_DITHERING_Y4: libc::c_uint = 0x4000;
pub const ZELDA_EPDC_FLAG_USE_REGAL: libc::c_uint = 0x8000;

pub const EPDC_FLAG_USE_DITHERING_PASSTHROUGH: libc::c_int = 0;
pub const EPDC_FLAG_USE_DITHERING_ORDERED: libc::c_int = 3;

#[cfg(test)]
mod tests {
    use super::*;

    // The kernel derives the ioctl number from the struct size, so it must match exactly.
    #[test]
    fn zelda_struct_size() {
        assert_eq!(mem::size_of::<MxcfbUpdateDataZelda>(), 88);
    }

    #[test]
    fn wario_struct_size() {
        assert_eq!(mem::size_of::<MxcfbUpdateData>(), 72);
    }

    // Three structs, three ioctl numbers: none can reach another platform's driver as its own.
    #[test]
    fn ioctl_numbers_differ() {
        let n = |size: usize| nix::request_code_write!(MAGIC, 0x2E, size);
        let (wario, zelda, mtk) = (n(mem::size_of::<MxcfbUpdateData>()),
                                   n(mem::size_of::<MxcfbUpdateDataZelda>()),
                                   n(mem::size_of::<MxcfbUpdateDataMtk>()));
        assert!(wario != zelda && zelda != mtk && wario != mtk);
    }

    #[test]
    fn mtk_struct_size() {
        assert_eq!(mem::size_of::<MxcfbUpdateDataMtk>(), 96);
    }
}
