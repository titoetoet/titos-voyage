//! For the apps' tests only.

/// This thread obeys file permissions, root too. The tests make a folder read-only to stand for a
/// full partition, and root (a container, a cloud session) would write there all the same: it gives
/// up CAP_DAC_OVERRIDE, in this thread alone. For anyone else, nothing changes.
pub fn obey_permissions() {
    #[cfg(target_os = "linux")]
    {
        // linux/capability.h: version 3, the calling thread (pid 0), two 32-bit halves of
        // [effective, permitted, inheritable].
        const CAP_DAC_OVERRIDE: u32 = 1;
        let header: [u32; 2] = [0x2008_0522, 0];
        let mut caps = [[0u32; 3]; 2];
        unsafe {
            assert_eq!(libc::syscall(libc::SYS_capget, header.as_ptr(), caps.as_mut_ptr()), 0, "capget");
            caps[0][0] &= !(1 << CAP_DAC_OVERRIDE);
            assert_eq!(libc::syscall(libc::SYS_capset, header.as_ptr(), caps.as_ptr()), 0, "capset");
        }
    }
}
