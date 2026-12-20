// Injects one-finger touches into an evdev node (default: the KOA3 touchscreen,
// /dev/input/event8), to drive Titos from SSH. Screen coordinates in portrait are the raw ones.
//
//   tap X Y [device]                  tap
//   tap hold X Y [MS]                 press for MS milliseconds (default 1000), then lift
//   tap drag X1 Y1 X2 Y2 [HOLD_MS]    press, wait HOLD_MS (default 1000), slide to X2 Y2, lift
//
// Build and install: `mise run kindle:tap-install`.
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::{env, thread, time::Duration};

const DEFAULT_DEVICE: &str = "/dev/input/event8";

fn ev(out: &mut Vec<u8>, kind: u16, code: u16, value: i32) {
    out.extend_from_slice(&0i32.to_ne_bytes()); // tv_sec (32-bit ARM)
    out.extend_from_slice(&0i32.to_ne_bytes()); // tv_usec
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(&code.to_ne_bytes());
    out.extend_from_slice(&value.to_ne_bytes());
}

fn frame(out: &mut Vec<u8>, x: i32, y: i32, pressure: i32) {
    // Titos (like the KOA3 touchscreen) expects every frame to carry the tracking id,
    // the position and the pressure: a frame without them reads as the finger lifting.
    ev(out, 3, 0x39, 4242);        // ABS_MT_TRACKING_ID
    ev(out, 3, 0x35, x);           // ABS_MT_POSITION_X
    ev(out, 3, 0x36, y);           // ABS_MT_POSITION_Y
    ev(out, 3, 0x3a, pressure);    // ABS_MT_PRESSURE
    ev(out, 0, 0, 0);
}

fn down(f: &mut File, x: i32, y: i32) {
    // The kernel drops values equal to the slot's previous ones: two frames with
    // different values make sure the position and touch size get through.
    let mut out = Vec::new();
    ev(&mut out, 1, 330, 1);       // BTN_TOUCH
    ev(&mut out, 1, 325, 1);       // BTN_TOOL_FINGER
    frame(&mut out, x + 1, y + 1, 37);
    frame(&mut out, x, y, 41);
    f.write_all(&out).unwrap();
}

fn motion(f: &mut File, x: i32, y: i32, pressure: i32) {
    let mut out = Vec::new();
    frame(&mut out, x, y, pressure);
    f.write_all(&out).unwrap();
}

fn up(f: &mut File) {
    // Like the KOA3: the contact ends first, the touch keys are released in the next frame.
    let mut out = Vec::new();
    ev(&mut out, 3, 0x39, -1);
    ev(&mut out, 0, 0, 0);
    f.write_all(&out).unwrap();
    thread::sleep(Duration::from_millis(13));
    let mut out = Vec::new();
    ev(&mut out, 1, 330, 0);
    ev(&mut out, 1, 325, 0);
    ev(&mut out, 0, 0, 0);
    f.write_all(&out).unwrap();
}

fn open(dev: &str) -> File {
    OpenOptions::new().write(true).open(dev).unwrap()
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let num = |i: usize| -> i32 { args[i].parse().unwrap() };
    let ms = |i: usize| Duration::from_millis(args.get(i).and_then(|s| s.parse().ok()).unwrap_or(1000));
    match args.first().map(String::as_str) {
        Some("hold") => {
            let mut f = open(DEFAULT_DEVICE);
            down(&mut f, num(1), num(2));
            thread::sleep(ms(3));
            up(&mut f);
        },
        Some("drag") => {
            let mut f = open(DEFAULT_DEVICE);
            let (x1, y1, x2, y2) = (num(1), num(2), num(3), num(4));
            down(&mut f, x1, y1);
            thread::sleep(ms(5));
            const STEPS: i32 = 12;
            for i in 1..=STEPS {
                thread::sleep(Duration::from_millis(40));
                motion(&mut f, x1 + (x2 - x1) * i / STEPS, y1 + (y2 - y1) * i / STEPS, 37 + i % 2 * 4);
            }
            thread::sleep(Duration::from_millis(150));
            up(&mut f);
        },
        _ => {
            let mut f = open(&args.get(2).cloned().unwrap_or_else(|| DEFAULT_DEVICE.to_string()));
            down(&mut f, num(0), num(1));
            thread::sleep(Duration::from_millis(60));
            up(&mut f);
        },
    }
}
