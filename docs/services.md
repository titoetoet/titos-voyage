# Bước 1 – Service Amazon: giữ / tắt / chưa rõ (theo bằng chứng)

Tên job lấy từ `initctl list` trên máy mình (`docs/device/survey-2026-12-03.txt`).
Mỗi quyết định ghi rõ nguồn. Mã nguồn đã đọc trực tiếp ngày 2026-12-04 (xem mục Nguồn).

**Mức bằng chứng**
- **A** – đã chạy trên **đúng KOA3 5.18.2** (PrimitiveOS, có ghi chép test trên máy thật)
- **B** – dự án khác chủ động dừng trong mã nguồn (KOReader, Aristotle trên PW4 5.13)
- **C** – chỉ có trong thread diễn đàn / sơ đồ dependency, hoặc suy luận. **Mặc định không dừng.**

## 1. Cách dừng GUI: chỉ `stop lab126_gui`
| Quan sát | Mức | Nguồn |
|---|---|---|
| `stop lab126_gui` kéo theo: framework (cvm), pillow, kb, statusbar, splash, webreader, contentpackd, kfxreader, kfxview, kppmainapp, whisperstore, progressivedownloads, chk_enc_errors | A | PL `device-notes.md` (Upstart S6) |
| Qua framework kéo tiếp: framework_setup, fastmetrics, juno-acs-helper, **kmc**, **poll_daemons**, scanner, stored | A | như trên |
| **`x` không dừng theo** (chỉ dừng khi `stopping dbus` hoặc `stop_x`). Xorg, awesome, blanket vẫn chạy | A | như trên |
| MemAvailable 198 → 336 MB (+138 MB) chỉ với `stop lab126_gui` | A | PL `device-notes.md` S1 |
| Còn chạy sau đó: Xorg, awesome, blanket, powerd, wifid, appmgrd, volumd, lipc-daemon, dbus, todo, tmd, archive, rcm | A | như trên |
| Dừng framework làm `bootactions` chạy lại, `animator` vẽ đè lên màn hình → stop/kill | A | PL `supervisor.sh` |
| `trap "" TERM` quanh lệnh stop (framework gửi TERM cho process con) | B | KOReader, PL |

→ Bản trước của script stop tay từng job GUI là thừa. Giờ chỉ stop `lab126_gui`.

## 2. Dừng thêm (`STOP` trong script)
| Job | Mức | Nguồn |
|---|---|---|
| `todo`, `tmd`, `rcm`, `archive` | B | KOReader `TOGGLED_SERVICES`, Aristotle `EXTRA_LAB126` |
| `otav3`, `otaupd` | B | như trên. Trên máy mình đã dừng sẵn (jailbreak đổi tên binary thành `.bck`) |
| `stored`, `scanner` | B | KOReader, Aristotle `EXTRA_FRAMEWORK`. Thường đã dừng theo framework (A) |
| `statusbar` | B | KOReader (chỉ khi có `/etc/upstart/statusbar.conf`, test trên PW6, PW4). Đã dừng theo GUI (A) |
| `perfd` | B | Aristotle |
| `dmld`, `fastmetrics`, `clickstream_logging` | B | Aristotle. `fastmetrics` dừng theo framework (A) |

KOReader chỉ stop danh sách này khi **giữ** framework. Ở chế độ `--framework_stop` nó chỉ `stop lab126_gui`.
Aristotle thì làm cả hai việc (dừng GUI rồi dừng danh sách trên), giống script mình.

## 3. `STOP_TRY` (bật từ 2026-12-04: máy chỉ đọc EPUB)
Đang dừng: `phd ttsorchestrator btfd playermgr playermgr_limit minerva_service minervad ace_messaging_service ace_eventmgr acedropboxd`.
Đã kiểm: sau 30 giây không job nào tự lên lại, lipc và Wi‑Fi vẫn chạy. RAM khả dụng ~373 MB. Giữ `x`, `demd`, `dpmd`, `stackdumpd`.
| Job | Mức | Ghi chú |
|---|---|---|
| `phd` | C | MobileRead (Kindle Clock). Chưa đọc trực tiếp thread |
| `minervad`, `minerva_service` | C | Chỉ có tên trong sơ đồ dependency |
| `x` | C | Kindle Clock có stop x. PL giữ X và đọc input song song với Xorg (Xorg không grab độc quyền) |
| `ttsorchestrator`, `playermgr*`, `btfd` | C | Chỉ suy luận từ tên |
| `mcsd`, `kindlesyncservice`, `minervaproxy` | – | Không có trên máy mình (hoặc đã dừng sẵn) |

## 4. Giữ (`KEEP`)
| Job | Mức | Lý do / nguồn |
|---|---|---|
| `powerd`, `volumd`, `wifid`, `lipcd`, `dbus`, SSH/USB net | A+B | Aristotle giữ đúng nhóm này. PL: powerd/Wi‑Fi vẫn chạy bình thường |
| `cmd`, `wifim`, `wifis` | C | Phần còn lại của Wi‑Fi. Chỉ tắt radio qua lipc, không stop daemon |
| `kmc`, `poll_daemons` | A | Không stop tay, nhưng **vẫn dừng theo framework** (do upstart). Hệ quả: lệnh `kpm` có thể không chạy được khi đang ở custom mode |
| `deviced`, `dynconfig`, `syslog`, `logmgr`, `cron`, job điều phối | C | Thận trọng: chưa có nguồn nào dừng chúng |

`poll_daemons` (process `pmond`) giết những process ngừng phản hồi. Nó chỉ nguy hiểm khi **SIGSTOP**
(đóng băng) framework, như Aristotle gặp trên PW4. Script mình **stop** chứ không đóng băng, và
pmond cũng dừng theo framework, nên không đụng tới.

## 5. Những việc bắt buộc khác khi không có framework
| Việc | Mức | Nguồn |
|---|---|---|
| **Giữ `com.lab126.kaf frameworkStarted = 1`.** Không có: nút nguồn không sleep, Wi‑Fi không lên lại sau wake. Có: sleep/wake bằng nút nguồn chạy | A | PL S2/S2b, `holder.lua`; KOReader `frameworkStopped()` |
| Kill holder **trước** `start lab126_gui` (dùng KILL nếu TERM bị bỏ qua), nếu không: "Duplicate service name (com.lab126.kaf)" | A | PL v0.1.8 |
| Trước `start lab126_gui`, kiểm tra `lipc-get-prop com.lab126.system usid`. Không trả lời → `restart lipcd` | A | PL v0.1.6 |
| **Không start tay `stored` trước `framework_ready`**: mỗi lần tính là một restart, 5 lần liên tiếp thì máy reboot | B | Aristotle `takeover.sh` |
| `framework_ready` đến ~40 giây sau `start lab126_gui`, rồi mới tới `kppmainapp` | A | PL |
| Gập bao da: blanket vẽ màn hình chờ Amazon. Mở bao: màn hình trắng (không ai vẽ lại) | A | PL S2 |
| Gọi từ thư viện (scriptlet): script phải chạy tiếp cho tới khi xong, nếu không appmgrd kẹt và báo "application error" | A | PL v0.1.7 |
| Công tắc có sẵn: có `/mnt/us/DONT_START_FRAMEWORK` thì framework không start khi boot | A | PL (đọc `framework.conf`). Ứng viên cho Bước 7 |

Script đã làm 5 việc đầu. Màn hình chờ khi mở bao, scriptlet và Bước 7 để cho launcher.

## 6. Nguồn
- KOReader: `platform/kindle/koreader.sh` (dòng 78–83 `TOGGLED_SERVICES`, 218–231 `--framework_stop`)
  https://github.com/koreader/koreader/blob/master/platform/kindle/koreader.sh
- PrimitiveOS (KOA3 5.18.2, Rust): `docs/device-notes.md`, `deploy/supervisor.sh`, `deploy/boot.sh`, `deploy/holder.lua`
  https://github.com/PrimitiveOS/kindle-primitive-launcher
- Aristotle (fork Plato, PW4 5.13.x): `device/app/takeover.sh`
  https://github.com/piotrkowski/aristotle
- MobileRead "Kill unnecessary background services" (07/2024): chưa đọc trực tiếp, chỉ dùng cho mức C.

## 7. `power-watch.sh`: pin khi ngủ, tắt Wi‑Fi (2026-12-06)
`system/scripts/power-watch.sh`, chép vào `/var/local/titos/scripts/` cùng các script khác. `titos.sh`
chạy nó (`setsid sh scripts/power-watch.sh`) suốt vòng lặp, dừng bằng `power-watch.sh stop` khi vòng lặp
kết thúc. Mỗi lúc chỉ một bản: bản mới dừng các bản cũ (và `lipc-wait-event` của chúng) trước khi chạy.
Cả hai đều bằng SIGKILL: shell mở từ SSH (deploy, chạy lại titos.sh bằng tay) thừa hưởng SIGTERM bị chặn
(SigBlk 4003, như watcher của `usb-ssh.sh`), TERM không tới. Pid ở `/tmp/power-watch.pid`. BusyBox thuần.
- Nghe `goingToScreenSaver` / `outOfScreenSaver` của powerd (`lipc-wait-event -m`, qua FIFO; chết thì
  chạy lại; thoát thì `kill -9` vì nó bỏ qua TERM). Mỗi lần ghi một dòng vào `/var/local/titos/battery.log`:
  `<epoch> sleep|wake <pin %> <sạc 0|1> <ngày giờ>` (pin: `battLevel` của powerd, không có thì sysfs;
  sạc: `max77796-charger/status`). Quá 64 KB thì giữ 1000 dòng cuối.
- Tắt Wi‑Fi (`scripts/wifi-disable.sh`) khi ngủ (`WIFI_OFF_ON_SLEEP=1`) và sau `WIFI_IDLE_MIN` phút rảnh
  (mỗi phút rx+tx của wlan0 trong `/proc/net/dev` tăng < `IDLE_BYTES`, mặc định 16 KB). **Không bao giờ**
  khi: có phiên SSH qua Wi‑Fi (ESTABLISHED tới cổng SSH trên IP wlan0), Wi‑Fi Transfer đang chạy, hoặc
  đang chọn SSH qua Wi‑Fi (`/var/local/usb-ssh/wifi`, `usb-ssh.sh wifi on`: máy để được với tới qua Wi‑Fi).
  Lý do giữ/tắt ghi vào `info.log`. Không tự bật lại Wi‑Fi.
- `/var/local/titos/power.conf` (`KEY=số`, Settings → Power & Sleep ghi): `WIFI_IDLE_MIN` (0 = không bao
  giờ, mặc định 15), `WIFI_OFF_ON_SLEEP` (mặc định 1), `IDLE_BYTES`.
- Settings → Power & Sleep → "Battery drain asleep": %/giờ trong 7 ngày (tổng % mất / tổng giờ ngủ; bỏ
  lần ngủ đang sạc, < 10 phút, hay pin tăng), kèm các lần ngủ gần nhất.
- Thử trên PC: mọi đường dẫn đổi được bằng biến môi trường (`POWER_DIR`, `POWER_PID`, `NET_DEV`,
  `BATT_CAPACITY`, `CHARGER_STATUS`, `SSH_WIFI`, `WIFI_DISABLE`, `TICK`) với `lipc-*`, `netstat`,
  `ifconfig`, `pidof` giả trên `PATH`.

## Kết quả đo
| | MemAvailable |
|---|---|
| Bình thường (survey 2026-12-03) | 196 760 K |
| PL sau `stop lab126_gui` (KOA3, 2026-11-17) | ~336 MB |
| Custom mode của mình (2026-12-04, `on 300`) | 199 268 K → **378 728 K (+180 MB)** |

### Test 2026-12-04 trên máy (`docs/device/survey-20261204-134918.txt`)
- Dependency `start on`/`stop on` khớp đúng ghi chép của PrimitiveOS (mục 1).
- Ở custom mode: không job nào respawn sau 30 giây; `poll_daemons`, `kmc` dừng theo framework;
  `x`, `awesome`, `blanket` vẫn chạy; lipc trả lời `usid`; Wi‑Fi vẫn bật; dropbear (ppid 1) không bị ảnh hưởng.
- `off` qua hẹn giờ: `framework_ready` sau 40 giây, mọi job lên lại, không có file crash,
  không lỗi trùng `com.lab126.kaf`. Có một dòng `Duplicate service name (com.lab126.KSDKLibrary.UserData)`
  từ KPPMainApp – chưa rõ có xuất hiện khi boot bình thường không.
- **Nút nguồn ở custom mode (14:16, có holder): PASS.** `powerButtonPressed` → `goingToScreenSaver fparam=2`,
  bấm lại → `outOfScreenSaver fparam=1`. Sau wake: Wi‑Fi `CONNECTED`, SSH vẫn vào được, holder còn chạy.
  Chỉ sleep ~4 giây (trạng thái screensaver), chưa test suspend sâu (để lâu cho tới `readyToSuspend`).
- **Chưa test:** suspend sâu, sạc, USB mass storage, đèn nền. Bao da: chưa có.
- **Rút/cắm lại cáp USB (UI Amazon bình thường):** lần 14:11 (nghi là máy đang sleep) phía Kindle không lên lại
  `192.168.15.244` (ARP FAILED); lần 14:15 khi máy đã thức thì lên lại ngay. Chưa rõ nguyên nhân lần đầu.
  Cần test lại ở custom mode.
