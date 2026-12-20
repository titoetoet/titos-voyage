# Port Tito sang Kindle Oasis 2 (KOA2)

Repo này là bản clone của `../tito`, nhánh **`koa2`** (remote `tito` trỏ về `../tito`), để lấy được
thay đổi mới của tito bằng `git fetch tito && git merge tito/main`. Code nhận diện máy lúc chạy,
nên cùng một mã nguồn chạy được cả Oasis 2 lẫn Oasis 3; khác nhau chủ yếu là **target build**.

Tra cứu ngày 2026-12-11. Nguồn: KOReader `frontend/device/kindle/device.lua`, FBInk
`fbink_device_id.c`, KindleModding `kindles.json` / `jailbreaks.json`.

## 1. Oasis 2 so với Oasis 3, nhìn từ phần mềm

| | Oasis 3 | Oasis 2 | Tito làm gì |
|---|---|---|---|
| Board / SoC | "Stinger", i.MX7D | "Cognac", nền Zelda (i.MX7, cùng bus `30a30000.i2c`) | không đổi |
| Màn hình | 1264×1680, 300 dpi, EPDC Zelda | giống hệt (FBInk: `isKindleZelda`) | không đổi |
| Touch | `platform-30a30000.i2c-event`, cyttsp5 | cùng đường dẫn (controller **chưa xác nhận**) | quét capability, không đổi |
| Nút lật trang | 104 / 109 | giống | không đổi |
| Gia tốc kế | bma2x2, `ABS_PRESSURE` 15–18 | giống (KOReader dùng chung `KindleGyroTransform`) | không đổi |
| Đèn | trắng `lm3697-bl1` + ấm `lm3697-bl0` | **chỉ trắng** `max77796-bl` | `has_natural_light()` = false: ẩn thanh ấm, không gửi `currentAmberLevel` |
| Cảm biến sáng | 2 × MAX44009 | có (`hasLightSensor`), chip **chưa xác nhận** | vẫn đọc `alsLux` qua lipc |
| Pin | `max77796-battery`, `max77796-charger` | giống | không đổi |
| Firmware cuối | 5.18.2, **hard-float** | **5.16.2.1.1, soft-float** | target build mới (mục 2) |
| Serial (ký tự 4–6 của `/proc/usid`) | 11L 0WL 0WM 0WN 0WP 0WQ | 0LM 0LN 0LP 0LQ 0P1 0P2 0P6 0P7 0P8 0S1 0S2 0S3 0S4 0S7 0SA | `Device::detect()` |
| Sau jailbreak | KPM, Jobman | KUAL, MRPI (Jobman không chạy dưới 5.16.3) | extension KUAL `system/kual/tito` |

> Máy có mã không nằm trong danh sách vẫn chạy, nhưng bị coi là Oasis 3 (thanh đèn ấm hiện ra mà không có tác dụng).

## 2. Đã làm (nhánh `koa2`)

- **Nhận diện máy** (`crates/graphics/src/device.rs`): `Model::KindleOasis2`, `Device::detect()` đọc
  `$TITOS_MODEL` (`koa2`/`koa3`, cho emulator), rồi `/proc/usid`, mặc định Oasis 3. Có test.
- **Đèn** (`crates/platform/src/frontlight/kindle.rs`): Oasis 2 giữ độ ấm trong Tito, không gửi cho powerd.
  UI vốn đã ẩn thanh ấm khi `has_natural_light()` sai (Quick Panel, cửa sổ đèn, reader).
- **App Settings**: tên máy "Kindle Oasis (9th Gen)", ẩn mục "Warmer light in the evening" và lịch
  ấm trên dải ngày, không đọc/ghi `currentAmberLevel`.
- **Build soft-float**:
  - `deploy/target.sh`: target mặc định `armv7-unknown-linux-gnueabi` (glibc 2.19), đặt
    `KINDLE_TARGET=arm-unknown-linux-gnueabihf` để build lại cho Oasis 3.
  - `.cargo/config.toml`: ABI soft nhưng vẫn dùng VFPv4/NEON của Cortex-A7 (rustc cảnh báo
    "unstable feature" — bình thường), giữ `-z lazy` như Oasis 3.
  - `deploy/build-softfloat-libs.sh` (`mise run koa2:libs`): build FreeType 2.13.3 + HarfBuzz 10.2.0
    bằng Zig vào `libs-softfloat/` (thư viện của Plato là hard-float, không nạp được trên Oasis 2).
    Không cần libpng/zlib/bzip2 riêng, không dính C++ runtime.
  - `apps/home/build.sh`, `apps/home/dist.sh`, `deploy/app-dist.sh`, `crates/graphics/build.rs`,
    `mise.toml` dùng chung target đó.
- **Khởi chạy bằng KUAL** (`system/kual/tito/`): menu *Start Tito* và *Probe hardware*;
  `mise run koa2:install` chép lên `/mnt/us/extensions/tito`.
- **Script dò phần cứng** chỉ đọc: `system/kual/tito/bin/probe.sh` (từ KUAL ghi
  `/mnt/us/koa2-probe.txt`), `mise run koa2:probe` (qua SSH, lưu vào `probe/`).

**Đã kiểm chứng trên PC (2026-12-11):**
- `mise run tito:build` và `deploy/app-dist.sh --build settings` build xong. Binary là ELF ARM EABI5
  soft-float, interpreter `/lib/ld-linux.so.3`, cần glibc ≥ 2.18, có lệnh VFP.
- `mise run tito:dist`: `apps/home/dist/` 45 MB, chỉ hai thư viện C (`libfreetype.so.6`, `libharfbuzz.so.0`).
- Test host của `graphics`, `platform`, `settings` đều qua.

**Chưa kiểm chứng (cần máy thật):** mọi thứ chạy trên Oasis 2.

## 3. Các bước tiếp theo — làm cùng nhau

1. **Bạn**: làm `00-jailbreak-koa2.md` mục 0.1, gửi mình firmware, loại máy (Wi‑Fi hay 3G), đã đăng ký chưa.
2. **Bạn**: jailbreak (0.3), cài KUAL + MRPI (0.4).
3. **Cùng nhau**: SSH bằng USBNetwork (0.5) — gửi README của gói, mình hướng dẫn chi tiết.
4. **Bạn**: chạy probe (KUAL → Tito → Probe hardware, hoặc `mise run koa2:probe`), gửi file kết quả.
   Từ đó **mình** xác nhận/sửa: glibc (cần ≥ 2.18), `ld-linux.so.3`, tên thiết bị input,
   `flMaxIntensity` (Tito giả định 24), cảm biến sáng, UDC USB, tên job upstart cho `custom-mode.sh`.
5. **Mình**: chỉnh theo kết quả probe; **bạn**: `mise run tito:deploy` rồi `mise run koa2:install`,
   mở KUAL → Tito → Start Tito, chạy checklist ở `docs/tito/KINDLE.md` mục 4 (chạm 4 hướng, nút lật
   trang, đèn, ngủ/dậy, pin).
6. **Sau đó**: các app khác (`mise run <app>:deploy`), rồi phần USB/SSH của Tito.

## 4. Chỗ còn phụ thuộc Oasis 3 / FW 5.18.2 (chưa sửa, chờ probe)

- `system/scripts/usb-ssh.sh`, `system/scripts/power-watch.sh`: dựa vào **dropbear của Jobman**
  (`/mnt/us/jobman`). Trên Oasis 2 phải đổi sang dropbear của USBNetwork. Chế độ USB drive/SSH
  trong Tito chưa dùng được cho tới khi sửa.
- `system/custom-mode.sh`: tắt framework Amazon, danh sách job đo trên 5.18.2; bản vá KPP tự bỏ qua
  vì md5 khác (đúng ý). Cần thử trên 5.16.2.1.1.
- `system/kpm-app.sh`, `system/applications/`, task `kindle:install`: dành cho KPM, không dùng trên Oasis 2
  (thay bằng `koa2:install`).
- Audiobooks: Oasis 2 có Bluetooth (Audible), nhưng `btfd`/`audiomgrd` trên 5.16.2 chưa kiểm tra.
- Các chú thích/README trong app vẫn ghi "Kindle Oasis 3".

## 4b. Kết quả trên máy (2026-12-11, FW 5.16.2.1.1, mã 0SA)
Probe: `probe/koa2-*.txt`. Tito và Settings chạy; người dùng thử: lật trang (chạm, vuốt, nút), xoay,
đèn trắng, nút nguồn ngủ/thức, pin — **tất cả ổn**. Log: `Tito is running on a Kindle Oasis 2`, 1264×1680,
touch event9 (cyttsp5_mt), nút event4 (gpio-keys), gia tốc kế event8 (bma_interrupt), glibc 2.20, flMaxIntensity 24.

Hai lỗi chỉ có trên glibc 2.20 soft-float, đã sửa:
- `unexpected reloc type 0xfc` khi nạp thư viện zig link với BIND_NOW (mặc định của zig): link FreeType/HarfBuzz với
  `-Wl,-z,lazy` (build-softfloat-libs.sh). Vẫn lỗi nếu ép `LD_BIND_NOW=1`: đừng đặt biến đó.
- `undefined symbol: __aeabi_read_tp` (glibc thật không export, stub 2.19 của zig thì có): rustflags
  `+read-tp-tpidruro` cho code của mình, và `crates/graphics/src/lib.rs` tự định nghĩa `__aeabi_read_tp`
  (mrc p15 TPIDRURO) cho std dựng sẵn.

Cách mở Tito (2026-12-11, `mise run koa2:install`), như Oasis 3:
- **Tự mở khi boot**: `/mnt/us/emergency.sh` (`system/emergency.sh`), do `/etc/upstart/kmc.conf` của jb.sh chạy ở
  `framework_ready`; UI Amazon lên trước, 20 giây sau `tito.sh` tắt nó. Đã thử reboot: Tito tự mở, SSH Wi-Fi tự bật lại
  (cờ `/var/local/usb-ssh/wifi`).
- **`;kpm launch tito`** trong ô tìm kiếm của UI Amazon: launcher `/mnt/us/Applications/Tito/tito.sh`, gói kpm `local`
  (`kmc/kpm/packages/tito/launch.sh` + một dòng trong `kpm.db`). jb.sh đã vá `;kpm` vào `/app/kpp_app_cmds.json` và
  `debug_cmds.json`. `kpm.db` có bảng STRICT, sqlite3 của FW 5.16.2 không đọc được, nên đăng ký trên PC:
  `deploy/koa2-kpm-app.sh add|remove` (thay cho `system/kpm-app.sh` của Oasis 3).
- Lối thoát: tạo `/mnt/us/DISABLE_LAUNCHER` qua USB. Scriptlet cũ (`system/scriptlets/`) chép tay vào `documents/` nếu cần.

Thư viện UI Amazon đã dọn: bỏ `JAILBROKEN.txt`, scriptlet Tito/SSH/Probe, báo cáo lỗi KPPMainApp; bỏ `winterbreak2/`,
`koa2-probe.txt` (bản sao ở `probe/`). Giữ `kmc/`, `jobman/` (dropbear), `custom/`, `libkh/`, `tito-koa2/`.
Đã deploy (2026-12-11, `mise run apps:deploy`): Tito, Settings, Notes, Calculator, Sudoku, Flashcards, Audiobooks,
Wi-Fi Transfer, File Manager; cả 8 app nạp đủ thư viện trên máy. Audiobooks (Bluetooth) chưa thử trên 5.16.2.

## 5. Emulator

`TITOS_MODEL=koa2 mise run titos:emulator` để xem giao diện như Oasis 2 (không có thanh ấm).
