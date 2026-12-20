//! Drawing, shared by Titos and the apps: geometry (`geom`, with the `pt!`, `rect!`, `vec2!`,
//! `bndr!` macros), colors, the screen's description (`device`), the `Framebuffer` trait,
//! `Pixmap` and the drawing primitives, and text (`font`: FreeType and HarfBuzz).
//!
//! Nothing here knows about the Kindle's hardware (that's the platform layer) or about views.
//! Mostly code from Plato.

#[macro_use]
pub mod geom;
pub mod color;
pub mod unit;
pub mod device;
pub mod framebuffer;
pub mod font;
pub mod image;

// The Kindle Oasis 2 (soft-float FW 5.16.2, glibc 2.20): Rust's prebuilt std for
// armv7-unknown-linux-gnueabi reads its thread-locals through `__aeabi_read_tp`, which zig's
// glibc 2.19 stubs export but the Kindle's real ld.so/libc don't ("undefined symbol:
// __aeabi_read_tp", 2026-12-11). Defined here, as glibc does internally: TPIDRURO, set by the
// kernel. Only r0 is written, as the EABI requires of it. Our own code reads TPIDRURO inline
// (.cargo/config.toml: +read-tp-tpidruro). An archive member: the linker takes it because std
// asks for the symbol, so every binary linking `graphics` gets it.
#[cfg(all(target_arch = "arm", target_os = "linux", target_abi = "eabi"))]
core::arch::global_asm!(
    ".globl __aeabi_read_tp",
    ".type __aeabi_read_tp, %function",
    ".p2align 2",
    "__aeabi_read_tp:",
    "mrc p15, 0, r0, c13, c0, 3",
    "bx lr",
    ".size __aeabi_read_tp, . - __aeabi_read_tp",
);
