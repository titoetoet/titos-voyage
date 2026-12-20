//! The Kindle's framebuffer (mxcfb ioctls on /dev/fb0). Goes to the platform crate.

mod linuxfb_sys;
mod mxcfb_sys;
mod kindle;

pub use self::kindle::KindleFramebuffer;
