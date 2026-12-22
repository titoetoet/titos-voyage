# Port Titos sang Kindle Voyage (KV)

Tra cứu ngày 2026-12-20. Nguồn: KOReader `frontend/device/kindle/device.lua` (`KindleVoyage`, `kv_set`),
KOReader `frontend/device/input.lua` (rotation_map mặc định), koreader-base `ffi/framebuffer_mxcfb.lua`
(`refresh_k51`, `isREAGL`), FBInk `fbink_device_id.c` (`identify_kindle`), `eink/mxcfb-kindle.h`,
`fbink.c` (`refresh_kindle`). Code nhận diện máy lúc chạy: cùng mã nguồn với Oasis 2/3 và Paperwhite 12.

## 1. Voyage so với Oasis 3, nhìn từ phần mềm

| | Oasis 3 | Voyage | Titos làm gì |
|---|---|---|---|
| SoC | i.MX7D "Zelda", Cortex-A7 | i.MX6 SoloLite "Wario" (codename Icewine), **Cortex-A9** | build soft-float nền Cortex-A9 (mục 2) |
| Firmware cuối | 5.18.2, hard-float | **5.13.6, soft-float** | dùng chung bản soft-float với Oasis 2 (gói `oasis2`) |
| Màn hình | 1264×1680, 300 dpi | 1072×1448, 300 dpi (Carta); panel **nằm ngang**: dọc là `rotate` **3** (đo trên máy, mục 8) | `dims` = (1072, 1448); `startup_rotation()` = 3; Titos vẽ theo framebuffer thật |
| EPDC | `mxcfb_update_data_zelda` (88 byte) | `mxcfb_update_data` gốc (**72 byte**), số waveform cũ | `update_kindle_wario` trong `kindle_fb/kindle.rs` |
| Waveform | GLR16 = 4, GC16 = 2, A2 = 6 | **REAGL = 8**, GC16 = 2, GC16_FAST = 3, A2 = 4, DU = 1, GL16_INV = 0xB | lật trang REAGL + FULL; GUI GC16_FAST; đêm: GL16_INV |
| Cờ | REGAL 0x8000, Y4 0x4000 | 0x8000 là **dither Y4** (không phải REAGL) | không gửi cờ riêng của Zelda; không dither phần cứng |
| Chờ update | `MXCFB_WAIT_FOR_UPDATE_COMPLETE` 0x2F | như vậy (Carta: `mxcfb_update_marker_data`) | không đổi |
| Touch | cyttsp5 | `/dev/input/event1` (`cyttsp4_mt`), toạ độ theo màn dọc upright (0–1071 × 0–1447) | quét capability; bỏ fallback đường dẫn i.MX7; mirror/swap tính theo rotation canonical |
| Nút lật trang | 104 tới / 109 lùi (nút trên = tới) | **PagePress** hai bên viền: **104 lùi / 109 tới** | `Device::page_forward_key()` |
| Xoay | dọc = `rotate` 0; đảo nút khi xoay 2, 3 | dọc = `rotate` **3**; đảo khi xoay canonical **1, 2** (rotation_map mặc định của KOReader) | `to_canonical`/`from_canonical`; `should_invert_buttons` |
| PagePress khi framework dừng | — | tắt theo framework | bật lại qua lipc `com.lab126.deviced fsrkeypad*Enable = 1` (như KOReader) |
| Gia tốc kế | bma2x2 | **không có** | `has_gyroscope()` = false |
| Đèn | trắng + ấm | **chỉ trắng** `max77696-bl`; lipc 0 **không tắt** | ẩn ấm; ở mức 0 ghi thêm `brightness` = 0 vào sysfs (như KOReader) |
| Cảm biến sáng | 2 × MAX44009 | có | qua lipc `alsLux` |
| Pin | `max77796-battery` | MAX77696, driver "wario": `/sys/devices/system/wario_battery/wario_battery0/battery_capacity`, `wario_charger0/charging` (0/1) | `battery/kindle.rs`, Settings (dự phòng `battLevel`/`isCharging` của powerd), `power-watch.sh` |
| Serial | `G0` + mã 3 ký tự (ký tự 4–6) | **`B0`/`90` + mã 2 ký tự hex (ký tự 3–4)**: 13 54 2A 4F 52 53 | mục 3 |

## 2. Build: soft-float, nền Cortex-A9

Bản soft-float của Oasis 2 trước đây build cho Cortex-A7 với VFPv4. Cortex-A9 của Voyage **không có**:
- lệnh nhân-cộng gộp của VFPv4 (`vfma`, `vfms`, `vfnma`, `vfnms`),
- lệnh chia nguyên phần cứng (`sdiv`, `udiv`).

Đã kiểm tra bằng `llvm-objdump` (2026-12-20): bản build cũ có `vfma`/`vfms` (crate `kurbo`, `pxfm`) và
`udiv` (`kurbo`) — Titos sẽ chết vì SIGILL trên Voyage ngay lần đầu chạy tới. Đã sửa:

- `.cargo/config.toml`: `target-cpu=cortex-a9`, `+vfp3,+neon,-vfp4` (Cortex-A7 của Oasis 2 vẫn chạy được).
  Build lại các crate: 0 lệnh `vfma`/`vfms`/`sdiv`/`udiv`; `.ARM.attributes` ghi `cortex-a9`, VFPv3, NEONv1.
- `deploy/build-softfloat-libs.sh`: FreeType/HarfBuzz `-mcpu=cortex_a9 -mfpu=neon`, ghi `libs-softfloat/.cpu`;
  `deploy/target.sh` tự build lại thư viện cũ (build cho Cortex-A7). `deploy/build-dropbear-koa2.sh` cũng vậy.
- `deploy/elf-cpu.py`: `titos-release.sh` dịch ngược mọi binary và `.so` của gói soft-float, **từ chối đóng
  gói** nếu còn lệnh Cortex-A9 không có. Cần `llvm-objdump` (`llvm-tools` đã thêm vào `mise.toml`); không có
  thì báo lỗi, không bỏ qua.

**Chưa kiểm chứng trên PC**: build trọn binary soft-float (máy chủ tải FreeType bị chặn trong môi trường thử),
nên chưa chạy `elf-cpu.py` trên thư viện C. Lần build sau trên máy bạn: `MISE_ENV=kv mise run titos:dist`
rồi `python3 -I deploy/elf-cpu.py apps/home/dist/titos apps/home/dist/libs/*`.

## 3. Rà soát "kiểu treo của Paperwhite 12" (docs/pw12/PORT.md §8)

Paperwhite 12 treo ở logo cây; nghi vấn chính là ioctl MTK và việc ghi rootfs (job upstart). Rà lại với Voyage
và với máy lạ:

1. **Serial kiểu cũ bị đọc như Paperwhite 12 — đã sửa.** Mọi chỗ (Rust, `installer.sh`, `autostart.sh`) đều cắt
   ký tự 4–6 mà không xem ký tự đầu. Serial Voyage `B0133H5…` có ký tự 4–6 là `3H5` (mã Paperwhite 12; cả
   `33W`, `33X`, `346`, `349`, `3H*`, `3J*` đều trùng được với mã Voyage `13`/`53`). Máy đó sẽ bị coi là
   Paperwhite 12: nhận ioctl MTK, **và `autostart.sh` ghi job upstart lên rootfs bằng `mntroot rw`** — đúng con
   đường nghi làm hỏng Paperwhite 12. Giờ: `B`/`9` đầu → mã ở ký tự 3–4 (như KOReader/FBInk); còn lại → 4–6.
   Một danh sách mã cho ba nơi: `crates/graphics/src/device.rs`, `system/scripts/kindle-model.sh` (dùng bởi
   `titos.sh`, `autostart.sh`), `system/install/installer.sh`; `tools/test-installer.sh` kiểm tra ba nơi khớp
   nhau trên từng mã, và Voyage có serial "giống Paperwhite" thì đi `emergency.sh`, không đụng rootfs.
2. **Máy lạ không còn bị đoán là Oasis 3 — đã sửa.** Trước: serial không có trong danh sách → coi là Oasis 3 →
   gửi ioctl Zelda tới một EPDC khác. Giờ: `titos.sh` không chạy (UI Amazon giữ nguyên, ghi một dòng vào
   `info.log`), binary tự thoát (mã 3) trước khi mở framebuffer, installer từ chối. Máy của bạn có mã chưa có
   trong danh sách: đặt `TITOS_MODEL=kv` (hoặc `koa2`, `koa3`, `pw12`) trong `config.sh`.
3. **Ioctl sai struct không tới được driver.** Ba struct (72, 88, 96 byte) cho ba số ioctl khác nhau (kích thước
   nằm trong số ioctl): driver nhận struct của nền khác sẽ từ chối, không đọc sai. Có test.
4. **Voyage không ghi rootfs.** Tự mở khi boot dùng `/mnt/us/emergency.sh` (kmc của jailbreak) như Oasis; chỉ
   Paperwhite 12 (nhận diện đúng) mới có job upstart.
5. **Đường vẽ Voyage cẩn thận như MTK**: vùng cắt theo màn hình, tối thiểu 2 px (KOReader: nhỏ hơn "might murder
   some kernels"), update FULL chờ update trước nếu nó mới gửi < 1,5 s, ioctl lỗi và lần chờ ≥ 1,5 s được ghi log
   kèm thời điểm epoch.
6. **Các script khác**: không ghi `/etc`, không `dd`/`mkfs`/`idme`. `usb-ssh.sh` ghi runtime PM vào đường dẫn
   USB của i.MX7 (không có trên Voyage: tự bỏ qua). `kpm-app.sh` trên FW cũ có thể không đọc được `kpm.db`
   (STRICT, như Oasis 2): chỉ báo lỗi, không ghi gì; đăng ký từ PC bằng `deploy/koa2-kpm-app.sh`.

## 4. Trước khi cài lên Voyage

1. Jailbreak (FW 5.13.6), chặn OTA, kiểm tra `ls /usr/bin/otaupd* /usr/bin/otav3*` chỉ còn `.bck`.
2. Probe trước: `tools/probe-kindle.sh <host>` — cần xác nhận: serial (2 ký tự sau `B0`), framebuffer
   (1072×1448? 8 bpp? `grayscale`), tên input touch và PagePress (mã 104/109), `flMaxIntensity` (Titos giả định 24),
   đường dẫn pin wario và định dạng `battery_capacity`, glibc (≥ 2.18 với build glibc 2.19), `/lib/ld-linux.so.3`, **kernel** (`uname -r`: FW 5.13.x
   có lẽ là Linux 3.0.35, dưới mức tối thiểu 3.2 mà Rust std chính thức hỗ trợ; std có đường lui cho các
   syscall mới nên nhiều khả năng vẫn chạy, nhưng chưa ai thử — Titos chết ngay lúc mở thì xem `info.log` trước).
3. Sao lưu: `tools/backup-emmc.sh <host>`.
4. Cài, rồi kiểm tra: chạm 4 góc đúng vị trí (đã kiểm 2026-12-21, mục 8), PagePress hai bên (vạch = tới,
   chấm = lùi), lật trang không bóng mờ (REAGL), chế độ tối, đèn về 0 tắt hẳn, ngủ/thức, pin.

## 5. Emulator

`TITOS_MODEL=kv mise run titos:emulator` để xem giao diện như Voyage (không thanh ấm, không tự xoay). Emulator
bắt đầu ở `startup_rotation()` (3 trên Voyage); lệnh script `rotate N` nhận rotation **canonical** (0 = dọc).
Emulator nạp mọi font trong `assets/fonts/fallback`, còn gói trên máy chỉ có font `FALLBACK` của từng app: ký tự
hiện được trên emulator có thể ra ô vuông trên máy (đã gặp ở Flashcards, mục 8).

## 6. Rà soát lần cuối (2026-12-20, sau khi gộp với các sửa lỗi của ba máy kia)

Đối chiếu lại với mã nguồn KOReader (`device.lua`, `input.lua`, `framebuffer_mxcfb.lua`) và FBInk
(`mxcfb-kindle.h`, `fbink.c`, `fbink_device_id.c`):

- **Khớp**: serial (`B`/`9` → ký tự 3–4, mã `kv_set`), struct `mxcfb_update_data` 72 byte, số waveform
  (REAGL 8, GC16_FAST 3, A2 4, DU 1, GL16_INV 0xB), `TEMP_USE_AUTO`, `refresh_k51` (hist_*, FORCE_MONOCHROME
  với DU, REAGL luôn FULL, đêm GL16_INV / GC16), chờ update bằng `mxcfb_update_marker_data` (Voyage không phải
  "Pearl"), đảo màu phần cứng được (`canHWInvert`), không dither phần cứng, PagePress 104 lùi / 109 tới, đảo
  khi xoay 1 và 2 (`rotation_map` mặc định), bật lại `fsrkeypad*Enable`, đèn `max77696-bl` và không tắt ở 0,
  pin `wario_battery`/`wario_charger`.
- **Build Cortex-A9 kiểm chứng**: biên dịch chéo `armv7-unknown-linux-gnueabi` (không LTO, để có mã máy)
  142 crate Rust của Titos: **0** lệnh `vfma`/`vfms`/`vfnma`/`vfnms`/`sdiv`/`udiv` (bộ quét thấy 3473 `vmul`
  trong kurbo: có đọc mã máy thật). Phần C (zstd, FreeType, HarfBuzz) chưa build được ở đây (thiếu sysroot):
  `elf-cpu.py` kiểm lúc phát hành.

Đã sửa thêm:

| Gì | Ở đâu |
|---|---|
| **Cold spots** của KOReader: màn cảm ứng của Voyage cũng nhận lúc bóp PagePress ở viền; một lần bóp thành phím **và** một cú chạm ở mép màn hình (lật hai trang, hoặc tới rồi lùi). Chạm bắt đầu trong 4 vùng của KOReader (toạ độ của panel) bị bỏ qua tới khi nhấc tay | `Device::touch_cold_spot`, `input.rs` |
| Thanh trạng thái của các app và Quick Panel đọc pin "wario" (`85%`, `charging` 0/1) | `crates/ui/src/widgets.rs` |
| Màn hình chính Classic: thẻ "đang đọc" (Continue) và lời chào **không bao giờ hiện** trên màn hình 1448 px (cần 640 px bên dưới, Voyage chỉ có ~510). Màn hình dọc giờ cần 440 px; Oasis dọc không đổi (đã so ảnh), màn hình ngang như cũ | `apps/home/src/view/home/mod.rs` |
| Installer: Voyage chỉ nhận gói `oasis2` (bản hard-float không build cho Cortex-A9); firmware hard-float trên Voyage (không có) thì từ chối | `system/install/installer.sh`, test |
| Màn hình USB drive: ảnh dựng sẵn là của Oasis (1264×1680): trên Voyage dùng chữ + nút đặt theo 1072×1448, touch `event1` | `system/scripts/usb-ssh.sh` |

Đã xem trên emulator (`TITOS_MODEL=kv`, 1072×1448): màn hình chính, trang sách, thanh công cụ, thẻ Light
(chỉ đèn trắng). Ô tự xoay ẩn (không gia tốc kế); khoá cảm ứng có (mở bằng giữ hai PagePress).

**Vẫn phải kiểm trên máy thật** (mục 4; phần lớn đã kiểm, xem mục 8): toạ độ cảm ứng (không đảo trục?), các cold spot có đúng chỗ PagePress
không, PagePress tới/lùi, `custom-mode.sh` trên FW 5.13.6 (danh sách job đo trên Oasis 3 FW 5.18.2), glibc của
FW 5.13.6 (build dùng glibc 2.19), định dạng `battery_capacity`, kmc/`emergency.sh` của jailbreak Voyage.

## 7. Rà soát thêm (2026-12-20)

- **Dithering ảnh**: EPDC của Voyage không dither phần cứng (KOReader: `canHWDither` chỉ có ở Zelda và MTK), và
  Titos không có dither phần mềm trên các đường vẽ nhanh. Trước đây nút "Image dithering" và cú vuốt góc dưới
  phải vẫn hiện trên Voyage nhưng không làm gì (chỉ nháy màn hình). Giờ: `Device::has_hw_dithering()` = false
  trên Voyage, framebuffer giữ dithering tắt, nút bị ẩn, cú vuốt không làm gì.
- **Kernel**: thêm vào danh sách kiểm ở mục 4.
- **Oasis 2**: bản soft-float giờ build cho Cortex-A9 (mục 2), nên Oasis 2 cũng nhận binary mới: thử lại trên
  Oasis 2 sau bản phát hành này.

## 8. Xoay, layout và kiểm trên máy thật (2026-12-21)

Đo trên Voyage FW 5.13.6 (kernel 3.0.35-lab126, glibc 2.20: Titos chạy được), commit `34de2367`.

### Panel nằm ngang: dọc là `rotate` 3

`/sys/class/graphics/fb0/rotate` = **3** khi cầm dọc (1072×1448, stride 1088); `rotate` 0 là 1448×1072 nằm ngang
(stride 1472). Touch (`cyttsp4_mt`, `event1`) báo toạ độ theo màn dọc upright, 0–1071 × 0–1447. Code cũ coi 0 là
dọc như Oasis: `ui::app::start_rotation` đưa mọi app về 0, nên app mở ra nằm ngang (Calendar ở 1448×1072).

Quy ước giờ:

- `display.rotation`, `fb.rotation()`, `set_rotation(n)`, `EntryId::Rotate(n)`, `RotateScreen(n)` vẫn là giá trị
  **thô** của framebuffer, như sysfs `rotate`.
- Mọi phép kiểm dọc/ngang, đảo nút, mirror/swap trục đi qua **canonical** (0 = dọc upright):
  `Device::to_canonical`/`from_canonical`, `orientation`, `should_swap_axes`, `should_mirror_axes`,
  `should_invert_buttons`. Phép tính tương đối (`(r + 1) % 4`, cử chỉ xoay) không cần đổi: Voyage chỉ lệch một hằng.
- `ui::app`: `start_rotation` trả dọc upright theo máy; `may_turn`/`rotation_allowed`/`auto_rotation` xét theo
  máy; thoát khi đang ngang thì trả về dọc upright (không phải `0`). Home khởi động qua `start_rotation`.
- Chỉ số gia tốc kế (canonical) đổi sang rotation thiết bị bằng `from_canonical` (`crates/platform/src/input.rs`).

### Script

| Gì | Ở đâu |
|---|---|
| Thanh tiến trình: hướng theo model (canonical); bộ ảnh Voyage `kv-*.png` 1072×1448 / 1448×1072 sinh bởi `tools/progress-screens.py`; thiếu ảnh của máy thì không vẽ | `system/progress.sh`, `system/progress/layout.sh` |
| `progress.sh end refresh`: FW 5.13.6 **không có `xrefresh`** (cũng không có fbink trên PATH). Chụp phần fb0 đang hiện lúc `begin` (`/var/run/custom-mode/progress.under`, ~1,6 MB, xoá khi Titos vẽ đè), chép lại + `eips -s`; không có ảnh hoặc máy đã xoay thì mở lại Home qua `appmgrd` | `system/progress.sh` |
| `custom-mode.sh off`: về dọc upright (`fb_upright`) trước khi trả màn hình cho UI Amazon; Voyage không có job `kppmainapp` → chờ sự kiện `framework_ready` mới trong syslog (trước: chờ đủ 120 s rồi báo chưa xong) | `system/custom-mode.sh` |
| `kindle-model.sh` chép vào `/mnt/us/custom/` cho `progress.sh`, `custom-mode.sh` | `system/scripts/kindle-setup.sh` |
| Màn hình USB drive: dọc/ngang và toạ độ chạm theo canonical | `system/scripts/usb-ssh.sh` |
| `mise kindle:install` trên kv/koa2: sửa `kpm.db` trên PC (sqlite3 trên máy không đọc bảng STRICT) | `mise.toml` |

### Layout 1072×1448 / 1448×1072

Ảnh Oasis trước/sau giống từng pixel, trừ ba chỗ cùng lỗi có sẵn trên Oasis: Thư viện ngang, Notes tìm kiếm ngang,
thanh Activity.

| App | Lỗi trên Voyage | Sửa |
|---|---|---|
| Home Classic | hai kệ, bìa còn 99×132 | bìa < 200 px thì một kệ "Recently added" |
| Thư viện | dải Recently Added chiếm chỗ, lưới 8 cột; ngang: bìa bị thanh dưới che | ẩn dải khi phần dưới < 700 px (dọc) / 350 px (ngang); lưới thu bìa |
| Chip lọc | "Favorites 0" đè "Recent ▾" | nút sắp xếp thu thành icon, chỉ chip đang chọn giữ số |
| Dashboard, Wibu (ngang) | hàng cuối bị bóp | hàng cố định co theo tỉ lệ (`home_layout.rs`) |
| Màn ngủ `clock:` | mất vòng Today's reading, Pinned notes | `intermission.rs` |
| Applications (ngang) | bảng đè thanh trạng thái (11 app) | đỉnh dưới thanh trạng thái, thêm cột (6×2) rồi mới thu hàng |
| Thanh Activity | lộ mặt trăng ảnh nền, 7 vạch khi chưa đọc | phủ kín, không vạch khi cả tuần chưa đọc |
| Bộ chọn ngày giờ | ~1150 px cố định, ngang tràn màn hình (cả Oasis) | hai cột khi ngang (`crates/ui/src/picker.rs`) |
| Calendar | tháng 6 tuần cắt hàng cuối | `month_sizes()`: trích 1 dòng, hàng 84–108 px |
| Settings | trang chính tách 2 trang; tiêu đề trơ cuối trang; Layout preview đẩy nút sang trang 2; làn đèn ấm trên máy không có đèn ấm | thu dòng link tới 75 %; ngắt trang theo chiều cao thật; phác hoạ ≤ 40 %; làn ấm theo `has_natural_light()` |
| File Manager | lưới 2 hàng thừa 330 px; "Rename" tràn nút | thêm hàng; bỏ icon khi nút hẹp |
| Wi-Fi Transfer | chỉ hiện 1 file nhận | hero gọn lại |
| Notes (ngang, tìm kiếm) | thẻ dưới bàn phím | thẻ thấp lại |
| Calculator | không còn dòng lịch sử | phím 135 → ~106 px |
| Flashcards | biểu đồ 7 ngày cao 0 px; "then □ □ Import" trên máy (NotoSans không có ⋮ →) | ô thống kê 150–200 px, biểu đồ ≥ 220 px; vẽ icon menu, dùng › |
| Audiobooks | hàng play/skip bị nút che; chấm của bìa chữ tràn | bìa 580 → 348 px; chấm theo cỡ bìa |

Sudoku, Rescue: không lỗi (Rescue còn 9 px ở hàng cuối).

### Kiểm trên máy (2026-12-21, chạm và phím giả lập)

Đạt: Home và 8 app mở dọc `rotate` 3, chạm 4 góc; PagePress dọc 109 tới / 104 lùi; thoát app trả `rotate` 3;
sách xoay ngang `rotate` 0, chạm đúng, thoát sách về dọc; UI Amazon ở `rotate` 3; kill Titos lúc ngang → Home Amazon
dọc; `custom-mode.sh off` (framework ready ~34 s); `progress.sh begin titos` ở `rotate` 3 và 0, `end refresh` trả
lại UI Amazon nguyên vẹn; màn hình USB drive ở hai hướng.

**Chưa kiểm**: PagePress bấm tay (nhất là khi ngang); drive mode thật (ảnh `titos.ext3` đang mount thì script từ
chối); lưới Applications ngang trên máy (Home luôn mở dọc; chỉ thấy trên emulator).

Lưu ý khi deploy: `titos:dist` không gồm các app — app sửa sau thì `<app>:deploy` riêng.

### Reboot 03:44 (2026-12-21)

Tắt máy theo thứ tự (`shutdown:begin:level=6`), không phải crash; không daemon nào ghi là đã yêu cầu, không phải
Titos (Calendar đang chạy) hay các monitor của Amazon (đều ghi log trước khi reboot). Chưa rõ nguồn; không lặp lại
(6 giờ sau vẫn chạy). Mọi lần tắt máy trên Voyage đều thành reboot "bẩn": `filesystems_keys` post-stop
`umount /keys` thất bại (board icewine không có `/keys`) → `system_monitor` hard-reboot sau 20 s. Đó là firmware
gốc, không phải Titos. Log của lần chạy trước: dòng `PRINTKBUF` trong `/var/local/log/messages_*.gz` đầu tiên
sau khi boot.

## 9. Repo riêng, ảnh ext3 cho /var/local nhỏ (2026-12-21)

Voyage phát hành từ repo riêng **`titoetoet/titos-voyage`** (public): `TITOS_RELEASE_DEST`, `update.rs`
`DEFAULT_URL`, installer, `kpm.json` (Pages) đều trỏ về đó. Lịch sử là lịch sử của `titoetoet/titos` (nên
số build đi tiếp: b1662 là bản đầu chạy trên Voyage); hai commit đầu của repo trên GitHub (bản sao ở
`be00742` và kho `.titos-store` trên FAT) được merge vào với `-s ours`: không lấy gì từ chúng.

`/var/local` của Voyage chỉ ~63 MB. Titos và các app nằm trong ảnh ext3 `/mnt/us/titos-voyage/titos.ext3`,
mount ở `/var/local/titos-store`; `/var/local/<app>` là symlink vào đó (`system/kv/store.sh`). Ảnh được
mount lúc khởi động bởi khối "titos-voyage store" trong `emergency.sh` của jailbreak (`system/kv/emergency.sh`
là bản trên máy). Cập nhật và `titos:deploy` giải nén vào `/var/local/titos` như trên Oasis, tức là vào ảnh.

Installer tự tạo ảnh trên một Voyage mới (2026-12-22): `store.sh create`, `mount`, cài, rồi `store.sh hook` chép
`store.sh` vào `titos-voyage/` và đặt khối vào `emergency.sh`. Mỗi bản cập nhật và `titos:deploy` chạy lại `hook`
(`kindle-setup.sh`), nên khối và `store.sh` trên máy luôn là của bản đang cài. `purge` chạy `store.sh remove`: xoá
ảnh khi trong đó không còn file nào, và trả cáp USB về ổ đĩa.

**Chưa thử trên máy**: tạo ảnh bằng `mke2fs` của installer trên Voyage mới (thời gian ghi 320 MB), khởi động lại sau
đó, và `purge`. Test trên PC thay `mount`/`umount` bằng thư mục.


## 10. Đồng bộ với bản Oasis (2026-12-22)

`titoetoet/titos` đã bỏ Voyage (`25139b1`, 2026-12-21). Commit đó được merge vào đây với `-s ours` (không lấy
gì), rồi mới merge phần còn lại của `main` (`6fd58ad`, đợt audit #22–#32). Nhờ vậy những lần `git merge` sau
từ `titoetoet/titos` không gỡ code Voyage nữa; chỗ nào bên kia sửa lại đúng phần đã gỡ thì git báo xung đột.

Sau mỗi lần merge, tìm những chỗ chia theo máy mà bên kia chỉ còn ba máy (`koa2 | koa3)`, `pw12`, `Model::`):
git không báo gì ở đó. Lần này phải thêm cho Voyage:

- `installer.sh`: "Open at startup" bật sẵn (bên kia: máy lạ thì coi như Paperwhite, để tắt).
- `installer.sh purge` (file `TITOS_UNINSTALL`): `/var/local/<app>` là symlink vào ảnh ext3, nên dọn nội dung
  trong ảnh chứ không chỉ xoá link, rồi bỏ luôn ảnh (§9).
- `system/kv/emergency.sh`: khối store chỉ mở Titos khi khối "titos autostart" còn trong file, tức là khi "Open at
  startup" bật (Settings → This Kindle, mới). Bản trên máy được thay khi cập nhật
  (`store.sh hook`, §9).
- File Manager: không cho xoá, đổi tên, chuyển `titos-voyage` (ảnh chứa Titos và ghi chú).
- `titos-package.sh`: kiểm tra lệnh Cortex-A9 (`deploy/elf-cpu.py`) trên gói `oasis2`, chuyển từ
  `titos-release.sh` sang.

## 11. Chỉ phát hành và cài cho Voyage (2026-12-22)

Repo này chỉ còn phát hành gói của Voyage (tên `oasis2`) và installer chỉ nhận Voyage. Code của Oasis 2, Oasis 3 và
Paperwhite 12 **giữ nguyên**, để còn merge được từ `titoetoet/titos`. Khi merge, giữ bản ở đây của: `release.yml`,
`platform()` và đoạn "Opening at startup" trong `installer.sh`, `voyage-only.sh`, phần kiểm tra gói trong
`titos-publish.sh`, `platforms` trong `installer-build.sh`, README và `index.html`.
