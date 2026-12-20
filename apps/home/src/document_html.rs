//! The reader's generated pages: system information as HTML (shown with the engine's HTML
//! document). Titos', not the engine's.

use std::env;
use std::fs;
use std::process::Command;
use fxhash::FxHashMap;
use nix::sys::statvfs;
use nix::sys::sysinfo;
use regex::Regex;
use crate::document::HumanSize;
use crate::settings::INTERNAL_CARD_ROOT;
use crate::device::CURRENT_DEVICE;

const CPUINFO_KEYS: [&str; 3] = ["Processor", "Features", "Hardware"];
const HWINFO_KEYS: [&str; 19] = ["CPU", "PCB", "DisplayPanel", "DisplayCtrl", "DisplayBusWidth",
                                 "DisplayResolution", "FrontLight", "FrontLight_LEDrv", "FL_PWM",
                                 "TouchCtrl", "TouchType", "Battery", "IFlash", "RamSize", "RamType",
                                 "LightSensor", "HallSensor", "RSensor", "Wifi"];

pub fn sys_info_as_html() -> String {
    let mut buf = "<html>\n\t<head>\n\t\t<title>System Info</title>\n\t\t\
                   <link rel=\"stylesheet\" type=\"text/css\" \
                   href=\"css/sysinfo.css\"/>\n\t</head>\n\t<body>\n".to_string();

    buf.push_str("\t\t<table>\n");

    buf.push_str("\t\t\t<tr>\n");
    buf.push_str("\t\t\t\t<td class=\"key\">Model name</td>\n");
    buf.push_str(&format!("\t\t\t\t<td class=\"value\">{}</td>\n", CURRENT_DEVICE.model));
    buf.push_str("\t\t\t</tr>\n");

    buf.push_str("\t\t\t<tr class=\"sep\"></tr>\n");

    for (name, var) in [("Code name", "PRODUCT"),
                         ("Model number", "MODEL_NUMBER"),
                         ("Firmware version", "FIRMWARE_VERSION")].iter() {
        if let Ok(value) = env::var(var) {
            buf.push_str("\t\t\t<tr>\n");
            buf.push_str(&format!("\t\t\t\t<td class=\"key\">{}</td>\n", name));
            buf.push_str(&format!("\t\t\t\t<td class=\"value\">{}</td>\n", value));
            buf.push_str("\t\t\t</tr>\n");
        }
    }

    buf.push_str("\t\t\t<tr class=\"sep\"></tr>\n");

    let output = Command::new("scripts/ip.sh")
                         .output()
                         .map_err(|e| eprintln!("Can't execute command: {:#}.", e))
                         .ok();

    if let Some(stdout) = output.filter(|output| output.status.success())
                                .and_then(|output| String::from_utf8(output.stdout).ok())
                                .filter(|stdout| !stdout.is_empty()) {
        buf.push_str("\t\t\t<tr>\n");
        buf.push_str("\t\t\t\t<td>IP Address</td>\n");
        buf.push_str(&format!("\t\t\t\t<td>{}</td>\n", stdout));
        buf.push_str("\t\t\t</tr>\n");
    }

    if let Ok(info) = statvfs::statvfs(INTERNAL_CARD_ROOT) {
        let fbs = info.fragment_size() as u64;
        let free = info.blocks_free() as u64 * fbs;
        let total = info.blocks() as u64 * fbs;
        buf.push_str("\t\t\t<tr>\n");
        buf.push_str("\t\t\t\t<td>Storage (Free / Total)</td>\n");
        buf.push_str(&format!("\t\t\t\t<td>{} / {}</td>\n", free.human_size(), total.human_size()));
        buf.push_str("\t\t\t</tr>\n");
    }

    #[cfg(target_os = "linux")]
    if let Ok(info) = sysinfo::sysinfo() {
        buf.push_str("\t\t\t<tr>\n");
        buf.push_str("\t\t\t\t<td>Memory (Free / Total)</td>\n");
        buf.push_str(&format!("\t\t\t\t<td>{} / {}</td>\n",
                              info.ram_unused().human_size(),
                              info.ram_total().human_size()));
        buf.push_str("\t\t\t</tr>\n");
        let load = info.load_average();
        buf.push_str("\t\t\t<tr>\n");
        buf.push_str("\t\t\t\t<td>Load Average</td>\n");
        buf.push_str(&format!("\t\t\t\t<td>{:.1}% {:.1}% {:.1}%</td>\n",
                              load.0 * 100.0,
                              load.1 * 100.0,
                              load.2 * 100.0));
        buf.push_str("\t\t\t</tr>\n");
    }

    buf.push_str("\t\t\t<tr class=\"sep\"></tr>\n");

    if let Ok(info) = fs::read_to_string("/proc/cpuinfo") {
        for line in info.lines() {
            if let Some(index) = line.find(':') {
                let key = line[0..index].trim();
                let value = line[index+1..].trim();
                if CPUINFO_KEYS.contains(&key) {
                    buf.push_str("\t\t\t<tr>\n");
                    buf.push_str(&format!("\t\t\t\t<td class=\"key\">{}</td>\n", key));
                    buf.push_str(&format!("\t\t\t\t<td class=\"value\">{}</td>\n", value));
                    buf.push_str("\t\t\t</tr>\n");
                }
            }
        }
    }

    buf.push_str("\t\t\t<tr class=\"sep\"></tr>\n");

    let output = Command::new("/bin/ntx_hwconfig")
                         .args(&["-s", "/dev/mmcblk0"])
                         .output()
                         .map_err(|e| eprintln!("Can't execute command: {:#}.", e))
                         .ok();

    let mut map = FxHashMap::default();

    if let Some(stdout) = output.and_then(|output| String::from_utf8(output.stdout).ok()) {
        let re = Regex::new(r#"\[\d+\]\s+(?P<key>[^=]+)='(?P<value>[^']+)'"#).unwrap();
        for caps in re.captures_iter(&stdout) {
            map.insert(caps["key"].to_string(), caps["value"].to_string());
        }
    }

    if !map.is_empty() {
        for key in HWINFO_KEYS.iter() {
            if let Some(value) = map.get(*key) {
                buf.push_str("\t\t\t<tr>\n");
                buf.push_str(&format!("\t\t\t\t<td>{}</td>\n", key));
                buf.push_str(&format!("\t\t\t\t<td>{}</td>\n", value));
                buf.push_str("\t\t\t</tr>\n");
            }
        }
    }

    buf.push_str("\t\t</table>\n\t</body>\n</html>");
    buf
}
