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
| Màn hình | 1264×1680, 300 dpi | 1072×1448, 300 dpi (Carta) | `dims` = (1072, 1448); Titos vẽ theo framebuffer thật |
| EPDC | `mxcfb_update_data_zelda` (88 byte) | `mxcfb_update_data` gốc (**72 byte**), số waveform cũ | `update_kindle_wario` trong `kindle_fb/kindle.rs` |
| Waveform | GLR16 = 4, GC16 = 2, A2 = 6 | **REAGL = 8**, GC16 = 2, GC16_FAST = 3, A2 = 4, DU = 1, GL16_INV = 0xB | lật trang REAGL + FULL; GUI GC16_FAST; đêm: GL16_INV |
| Cờ | REGAL 0x8000, Y4 0x4000 | 0x8000 là **dither Y4** (không phải REAGL) | không gửi cờ riêng của Zelda; không dither phần cứng |
| Chờ update | `MXCFB_WAIT_FOR_UPDATE_COMPLETE` 0x2F | như vậy (Carta: `mxcfb_update_marker_data`) | không đổi |
| Touch | cyttsp5 | `/dev/input/event1` theo KOReader | quét capability; bỏ fallback đường dẫn i.MX7 |
| Nút lật trang | 104 tới / 109 lùi (nút trên = tới) | **PagePress** hai bên viền: **104 lùi / 109 tới** | `Device::page_forward_key()` |
| Xoay | đảo nút khi xoay 2, 3 | đảo khi xoay **1, 2** (rotation_map mặc định của KOReader) | `should_invert_buttons` |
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
4. Cài, rồi kiểm tra: chạm 4 góc đúng vị trí (giả định touch theo framebuffer dọc như Oasis — **chưa kiểm**),
   PagePress hai bên (vạch = tới, chấm = lùi), lật trang không bóng mờ (REAGL), chế độ tối, đèn về 0 tắt hẳn,
   ngủ/thức, pin.

## 5. Emulator

`TITOS_MODEL=kv mise run titos:emulator` để xem giao diện như Voyage (không thanh ấm, không tự xoay).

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

**Vẫn phải kiểm trên máy thật** (mục 4): toạ độ cảm ứng (không đảo trục?), các cold spot có đúng chỗ PagePress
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

## 8. Repo riêng, và /var/local nhỏ (2026-12-20)

Voyage có repo riêng (`titoetoet/titos-voyage`, bản sao của `titoetoet/titos` ở `be00742`): bản phát hành,
installer và bản cập nhật của nó không đi chung với Oasis. Installer chỉ nhận Voyage. Audiobooks bị bỏ
(Voyage không có Bluetooth, không có loa).

**Vấn đề**: `/var/local` của Voyage chỉ khoảng 60 MB, gói Titos giải nén ra ~57 MB (Oasis 3: 232 MB) —
installer từ chối vì thiếu chỗ, và một bản cập nhật còn cần chỗ cho cả bản cũ lẫn bản mới.

**Cách cài trên Voyage** (`deploy/kindle-install.sh`):

- Gói được giải nén vào "kho" `/mnt/us/.titos-store/<id>/` (FAT, còn hàng GB).
- `/var/local/titos` và `/var/local/<app>` giữ nguyên hình dạng: tệp lớn (≥ 64 KB: binary, font, mẫu gạch
  nối…) là **symlink sang kho**; tệp nhỏ, mọi script, `libs/`, `titos-rescue`, `VERSION` là bản chép thật
  (~12 MB với bản b1660). Lúc `/mnt/us` đang xuất ra PC chỉ có script chạy (Titos đã thoát), nên chúng
  không được nằm trong kho.
- FAT không có hard link: gói mang `titos/scripts/package.list` (`deploy/release-link.py`) ghi tệp nào trùng
  tệp nào; kho giữ mỗi tệp một lần (binary chung của các app: một bản). Số tệp và số byte trong danh sách
  được đối chiếu sau khi giải nén.
- Đổi tên từng mục, `.prev`, `rollback.sh` làm việc trên symlink như cũ. Kho không còn symlink nào trỏ
  tới thì bị xóa (`kindle-install.sh --gc`): sau một bản cập nhật còn hai kho (bản đang chạy và `.prev`).
- `mise run titos:deploy` / `<app>:deploy` (tar qua SSH) cũng vào kho.
- Xóa `/mnt/us/.titos-store` từ PC thì Titos không chạy được nữa (UI Amazon trở lại); chạm "Titos" trong
  Library để cài lại.

**Chưa kiểm trên máy thật** (đã chạy `tools/test-installer.sh` trên PC: cài, cập nhật, rollback, deploy):

1. `df -k /var/local /mnt/us` trên Voyage: cần ~16 MB trống trên `/var/local` để cài, ~28 MB để cập nhật.
2. `tar` của BusyBox trên FW 5.13.6 đi tiếp sau khi không tạo được hard link trên FAT (mã nguồn BusyBox
   1.17: chỉ in lỗi). Nếu nó dừng: installer báo "Giải nén không đủ" trong `titos-install.log`, không cài gì.
3. Chạy binary từ `/mnt/us` (KOReader, FBInk vẫn chạy từ đó), và cắm cáp USB khi Titos đang chạy: Titos
   phải thoát xong thì volumd mới tháo được `/mnt/us`.
4. Bản phát hành: Kindle tải từ `github.com/titoetoet/titos-voyage/releases` không đăng nhập — repo đang
   **private** thì không tải được; phải để public (hoặc đặt bản phát hành ở nơi khác) trước khi cài bằng
   installer.
