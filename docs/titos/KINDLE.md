# Titos trên Kindle Oasis 3

Titos là bản fork của Plato, viết lại phần phần cứng để chạy trên Kindle Oasis 3 (KOA3).
Titos **chỉ đọc EPUB** và **chỉ chạy trên Kindle** (cùng emulator trên PC để phát triển).
Tra cứu ngày 2026-12-03.

## 1. Kết quả nghiên cứu

### Đã có ai port Plato sang Kindle chưa?
- **Chưa có bản nào cho Oasis 3.** Mọi fork đang hoạt động của Plato đều nhắm tới Kobo (hoặc reMarkable).
- Dự án gần nhất là [piotrkowski/aristotle](https://github.com/piotrkowski/aristotle) (AGPL, tạo 2026-10, mới chỉ 1 sao).
  Nó dùng `plato-core` cho **Kindle Paperwhite 4** (nền Rex). Cách làm:
  - Màn hình: ioctl `MXCFB_SEND_UPDATE_REX`.
  - Input: quét `/dev/input` rồi `EVIOCGRAB`.
  - Đèn và pin: đọc sysfs.
  - Sleep: giao cho `powerd` qua `lipc-wait-event` / `lipc-set-prop`.

  Titos làm theo hướng tương tự, nhưng cho nền Zelda (KOA3).

### Phần cứng KOA3 và cách Titos xử lý

| Phần | KOA3 | Titos |
|---|---|---|
| Máy | Serial `/proc/usid`, ký tự 4–6 ∈ `11L 0WQ 0WP 0WN 0WM 0WL` | Chỉ hỗ trợ KOA3, nên không cần dò model: `Device::kindle_oasis_3()` (`device.rs`) |
| Màn hình | 1264×1680, 300 dpi, EPDC "Zelda". Struct `mxcfb_update_data_zelda` 88 byte, ioctl `_IOW('F', 0x2E)` | `KindleFramebuffer` (`framebuffer/kindle.rs`, `mxcfb_sys.rs`) |
| Waveform | DU=1, GC16=2, GL16=3, GLR16/REAGL=4, A2=6, GCK16=8, GLKW16=9. Cờ REGAL 0x8000 | Partial → GLR16+REGAL, Full → GC16, Fast → A2, đảo màu → GLKW16/GCK16 |
| Chờ refresh | `_IOWR('F', 0x2F, {marker, collision_test})` | `wait_for_update` |
| Touch | Multi-touch kiểu B. Fallback `/dev/input/by-path/platform-30a30000.i2c-event` | Quét capability (`ABS_MT_POSITION_X`) trong `kindle::scan_inputs` |
| Nút lật trang | 104 (trên = tới), 109 (dưới = lùi). Kernel **không** tự đảo khi xoay | Map trong `ButtonCode::from_raw`. Đảo ở rotation 2 và 3, khớp với KOReader |
| Gia tốc kế | `EV_ABS:ABS_PRESSURE`, giá trị 15 (UR), 16 (UD), 17 (landscape left), 18 (landscape right) | `kindle::accelerometer_events` đổi sang sự kiện xoay: 15→0, 18→1, 16→2, 17→3 (rotation 1 = đỉnh màn hình ở cạnh phải của máy dọc) |
| Đèn nền / ấm | `lm3697-bl1` (trắng), `lm3697-bl0` (cam), mức 0–24 | `lipc-set-prop com.lab126.powerd flIntensity / currentAmberLevel`. Tắt `flAuto` khi chạy |
| Cảm biến ánh sáng | 2 × MAX44009 (I²C 2-004a, 2-004b) | `KindleLightSensor`: `alsLux` qua lipc, sysfs làm dự phòng |
| Pin | `max77796-battery/capacity`, `max77796-charger/status` | `KindleBattery` |
| Nút nguồn, sleep | Do `powerd` giữ | Titos không đọc nút nguồn. Nghe `goingToScreenSaver` / `outOfScreenSaver` để vẽ màn hình ngủ |
| Hẹn giờ ngủ | `powerd` tự ngủ nếu không ai "chạm" bộ đếm | Mỗi lần có thao tác (tối đa 1 lần/phút) gọi `touchScreenSaverTimeout 1` |

Nguồn: FBInk `eink/mxcfb-kindle.h`, KOReader `frontend/device/kindle/device.lua` và `powerd.lua`.

### Đo trên máy thật (`mise run kindle:probe`, 2026-12-03, FW 5.18.2)
- Kernel 4.1.15-lab126, **glibc 2.20** (`/lib/libc-2.20.so`). Binary Titos cần ≥ 2.18, nên chạy được.
- Input devices:

| event | Tên | Dùng cho |
|---|---|---|
| event0 | `30370000.snvs:snvs-powerkey` | nút nguồn (116), do `powerd` giữ |
| event1 | `max77796-key` | nút nguồn (116), do `powerd` giữ |
| event2 | `hall_sensor_disp` | cảm biến nắp cover (EV_SW) |
| event3 | `gpio-keys` | **nút lật trang 104/109**, khớp code |
| event4, event5 | `max44009_als`, `max44009_als1` | cảm biến ánh sáng (EV_ABS) |
| event6 | `bma2x2` | gia tốc kế thô (ABS X/Y/Z) |
| event7 | `bma_interrupt` | **hướng xoay qua ABS_PRESSURE**, đúng thiết bị `kindle::scan_inputs` sẽ chọn |
| event8 | `cyttsp5_mt` | màn cảm ứng Cypress, multi-touch |

- Đèn: `flMaxIntensity = 24`, khớp với giả định 0–24. **`flAuto = 1`: `powerd` đang tự chỉnh độ sáng theo cảm biến** (xem mục Cảm biến ánh sáng).
- `powerd`: `screenSaverTimeout = 600` (10 phút), có `preventScreenSaver`, trong `status` có `drive_mode_state:1` (tắt).

## 2. Đã làm (nhánh `titos`)
- Đổi tên: crate `titos`, `titos-core`, binary `titos`, `APP_NAME = "Titos"`. Remote gốc đổi thành `upstream`.
- Thêm lớp phần cứng Kindle (bảng trên).
- **Thu gọn chỉ còn EPUB + Kindle** (2026-12-03):
  - Bỏ PDF, DjVu, CBZ, XPS, FB2, MOBI, TXT. Thư viện chỉ nhận `.epub`.
  - **Bỏ MuPDF.** Ảnh trong sách, ảnh bìa, thumbnail và icon SVG giờ dùng crate Rust `image` (PNG, JPEG, GIF, WebP) và `resvg` (SVG), trong `document/image.rs`.
  - Font fallback (CJK, Ả Rập, Ấn Độ, emoji…) trước nằm trong `libmupdf`, giờ đọc từ `fonts/fallback/`. `tools/fetch-fallback-fonts.sh` lấy chúng từ mã nguồn MuPDF.
  - Bỏ toàn bộ Kobo: danh sách model, framebuffer Kobo, đèn/pin/cảm biến kiểu Kobo, suspend tự quản, chia sẻ USB, nắp cover, RTC, NickelMenu, script Kobo.
  - Bỏ app phụ: từ điển, calculator, sketch, Touch Events, Rotation Values, importer, article fetcher.
  - Thư viện C còn lại: FreeType và HarfBuzz (kèm libpng, zlib, bzip2), lấy từ bản Plato 0.9.45 dựng sẵn.
- Đường dẫn sách: `/mnt/us/documents`.
- Đóng gói:
  - `contrib/titos.sh`, `contrib/app.toml` (cho launcher) và `contrib/titos-sample.toml`.
  - `scripts/` chứa các script Wi‑Fi qua lipc.
  - `dist.sh` đóng gói vào `dist/`.

### File cấu hình `titos.toml` (2026-12-10)

Cài đặt của Titos nằm trong `/var/local/titos/titos.toml`, theo schema riêng của Titos (không còn
schema phẳng của Plato trong `Settings.toml`). Các nhóm giống app Settings:

- `[appearance]` `dark-mode`.
- `[reading]` nút lật trang (`button-scheme`), `rotation-lock`, `finished`, `progress-line`,
  `edge-light`, font và lề mặc định (`font-folder`, `font-family`, `font-size`…,
  `ignore-book-css`), `web-links-file`; bảng con `button-hold`, `line-breaking`
  (ngắt dòng, gạch nối), `full-refresh` (`every`, `every-dark`, theo loại sách trong `kinds`),
  `touch` (vùng chạm hai ngón và cử chỉ góc dưới phải).
- `[light]` `on`, `intensity`, `warmth` (phần trăm); `[light.warmth-schedule]`; `[[light.presets]]`.
- `[night]` `dark`, `wifi-off`, `start`, `morning`.
- `[rest]` màn hình ngủ (`sleep-screen`, `power-off-screen`), ngưỡng pin
  (`battery-warning`, `battery-power-off`).
- `[home]` `layout`, `time-format`, `date-format`, `library` (thư viện đang hiện),
  `trash-size-limit`; `[[home.libraries]]` (`name`, `path`, `mode`, `sort`); `[home.import]`.
- `[connections]` `wifi`.

Mẫu đủ mọi khóa với giá trị mặc định: `apps/home/contrib/titos-sample.toml` (test
`settings::file::tests::the_sample_is_the_defaults` giữ nó khớp với code). Đường dẫn, quy tắc
`$TITOS_SETTINGS` và bảng chuyển khóa cũ → mới ở `crates/ui/src/titos_file.rs`.

- **Chuyển một lần, không mất gì:** khi Titos (hay Settings, Quick Panel của app khác) đọc cài
  đặt mà chưa có `titos.toml` nhưng có `Settings.toml` cùng thư mục, nó đọc file cũ, chuyển mọi khóa
  còn tác dụng sang chỗ mới (giữ nguyên giá trị), ghi `titos.toml` kiểu atomic (file tạm, fsync,
  rename) rồi đổi tên file cũ thành `Settings.toml.old` (giữ lại, không bao giờ xoá). Khóa lạ
  (không biết) giữ nguyên chỗ cũ; chỉ bỏ khóa của Plato không còn tác dụng trên máy này
  (`keyboard-layout`, `auto-suspend`, `[sketch]`, `[dictionary]`, các strip của reader,
  `dithered-kinds`, `address-bar`/`navigation-bar`/`max-levels`, cột/thumbnail/hook của thư viện…).
  `Settings.toml` cũ hỏng (không parse được) thì để nguyên, Titos chạy với mặc định.
- **`$TITOS_SETTINGS`** vẫn dùng được (Titos, Settings, mọi app): nó chỉ thẳng tới file cài đặt; nếu
  tên file là `Settings.toml` thì file dùng là `titos.toml` cạnh nó, và `Settings.toml` đó được chuyển.
- Script shell (`system/app-launcher.sh`, `apps/audiobooks/contrib/audiobooks.sh`) đọc
  `on`/`intensity`/`warmth` trong `[light]` của `titos.toml`.
- Deploy (`titos:deploy`) không đụng tới `titos.toml` và `Settings.toml.old` trên máy.

## 3. Build bằng mise

Toolchain và task nằm trong `../mise.toml`:
- Rust 1.92 và target `arm-unknown-linux-gnueabihf`.
- Zig 0.14 và cargo-zigbuild, dùng thay toolchain Kobo.
- patchelf và shellcheck.

```bash
mise install                 # cài toolchain (một lần)
mise run titos:check          # kiểm tra kiểu cho host và ARM
mise run titos:test           # unit test và test render EPUB
mise run titos:dist           # build ARM và đóng gói vào dist/
mise run titos:deploy         # chép sang $KINDLE_HOST:/var/local/titos
mise run titos:log            # xem info.log trên máy
mise run titos:emulator       # chạy giao diện trên PC (SDL2)
```

Trên PC, test và emulator dùng FreeType và HarfBuzz của hệ thống, không cần build gì thêm.

## 4. Đã kiểm chứng và chưa kiểm chứng

Đã kiểm chứng ngày 2026-12-03:
- `titos:check` sạch, không cảnh báo, cho cả host lẫn ARM.
- `titos:test`: 26 unit test và 1 test render EPUB. Test này tự tạo một EPUB có chữ Việt, chữ CJK, ảnh PNG và ảnh SVG, render trang đầu ở 1264×1680. Đã xem ảnh kết quả, hiển thị đúng.
- Binary ARM chỉ cần `libfreetype`, `libharfbuzz` và glibc ≥ 2.18.
- `dist/` còn 34 MB, trước khi thu gọn là 46 MB.

**Đã chạy trên máy (2026-12-04):** khởi động, cảm ứng, nhận đủ input.
Đã sửa: màn hình ngủ (Intermission) panic vì `document::open` không còn mở SVG từ khi bỏ MuPDF; icon và ảnh màn hình ngủ giờ dùng `document::image::Image`.

Thứ tự kiểm tra:

1. ~~glibc ≥ 2.18~~: đã xác nhận là glibc 2.20.
2. Trên máy, khi đã tắt framework (`custom-mode on`), chạy qua SSH:
   - [ ] `fbset` / `cat /sys/class/graphics/fb0/{bits_per_pixel,rotate}`: 8 bpp, rotate=0?
   - [ ] `./titos.sh` rồi xem `info.log`: dòng `Kindle inputs: …` có đủ touch, buttons, accelerometer không.
   - [ ] Refresh: chữ rõ, không bóng mờ. Full refresh có nháy.
   - [ ] Chạm đúng chỗ ở cả 4 hướng xoay. Nếu lệch thì sửa `mirroring_scheme` trong `device.rs`.
   - [ ] Xoay máy thì màn hình xoay theo (`FBIOPUT_VSCREENINFO` rotate trên driver Kindle).
   - [ ] Nút trên = tới, nút dưới = lùi, và vẫn đúng khi lật ngược máy.
   - [ ] Thanh đèn và ấm chỉnh được. Sau khi ngủ dậy, đèn về đúng mức.
   - [ ] Bấm nút nguồn: hiện màn hình ngủ của Titos rồi máy ngủ. Bấm lại: Titos trở lại.
   - [ ] Đọc 15 phút liên tục mà máy không tự ngủ (`touchScreenSaverTimeout`).
   - [ ] Pin và trạng thái sạc hiển thị đúng.
   - [ ] Mở một EPUB thật có ảnh JPEG lớn: tốc độ giải mã trên Cortex-A7 có chấp nhận được không.

## 5. Việc còn lại

### Chế độ USB (đã viết 2026-12-04, chưa thử drive mode thật)
**Đã làm:**
- Titos cài ở `/var/local/titos` (ext3, không bị xuất ra PC). Trên `/mnt/us` chỉ còn sách. `titos.toml` (cài đặt, trước là `Settings.toml`), `info.log` cũng ở `/var/local/titos`.
- `kindle::system_events` nghe thêm `com.lab126.volumd userstoreUnAvailable`. Khi nhận: đóng sách, lưu, thoát và tạo `/tmp/titos_userstore`.
- `titos.sh` thấy cờ đó thì vẽ "USB drive mode" bằng `eips`, chờ `driveModeState=0` và đọc được `/mnt/us/documents` (nếu cần thì `mntus mount`), rồi mở lại Titos.
- Chưa dùng `userstoreDeferUnmountRequest`: nếu `/mnt/us` biến mất trước khi Titos kịp lưu thì `.metadata.json` có thể không được ghi.

**Ghi chép cũ:**
Khi xoá code Kobo, luồng "Shared" của Plato bị bỏ mà chưa có bản thay thế cho Kindle.

Aristotle (`docs/pw4-reference.md`, `device/extension/agent/boot.sh`) đã đo trên PW4, firmware 5.13.6. KOA3 có thể khác, cần đo lại:
- Mặc định cổng USB chạy `g_mass_storage` và `volumd` xuất `/mnt/us` ra PC. **Trong lúc đó máy không ghi được `/mnt/us`.** `g_mass_storage` chỉ gỡ ra sau khi PC eject.
- Thuộc tính `com.lab126.volumd`:
  - `driveModeState`: 0 nghĩa là không ở drive mode.
  - `userstoreIsAvailable`.
  - `useUsbForNetwork`: đặt 1 thì cắm cáp **không** vào drive mode, cổng dùng làm mạng.
- Bẫy: sau khi chuyển từ storage sang network, `/mnt/us` vẫn còn nhưng `/mnt/base-us` mất, đọc thư mục báo `ESTALE`. Phải chạy `/usr/sbin/mntus mount`, nhưng chỉ khi không còn `g_mass_storage` và `driveModeState=0`.
- Aristotle tránh mất binary bằng cách chạy app từ `/var/local/aristotle/app`, không chạy từ `/mnt/us`.
- Máy đang dùng **mạng USB** (`192.168.15.244`, giống Aristotle). Nếu `useUsbForNetwork=1` thì cắm cáp sẽ không bao giờ vào drive mode, và vấn đề chỉ xảy ra khi chủ động bật drive mode.

**Đo trên KOA3 (2026-12-03):**
- `useUsbForNetwork = 1`, `driveModeState = 0`, `userstoreIsAvailable = 1`. Cổng USB đang là mạng (`g_ether`), nên **cắm cáp hiện không làm mất `/mnt/us`**.
- `/mnt/us` là `fuse.fsp` chồng lên `/mnt/base-us` (vfat trên `/dev/loop/0`), giống PW4.
- Tên sự kiện của `volumd`, lấy từ `/etc/lipc-daemon-events.conf`: **`userstoreUnAvailable`** và **`userstoreAvailable`**.
- `volumd` có cơ chế xin hoãn tháo ổ: ghi `userstoreDeferUnmountRequest`, rồi báo `userstoreReadyToUnMount` khi app đã sẵn sàng. Titos dùng được cơ chế này để kịp lưu trước khi `/mnt/us` biến mất.
- Chưa thử drive mode thật. Muốn thử phải đặt `useUsbForNetwork = 0`, và khi đó SSH qua cáp sẽ mất. Thứ tự sự kiện và cách hoãn tháo ổ cần đo lại khi có Wi-Fi SSH.

**Cần làm cho Titos:**
1. Nghe `userstoreUnAvailable` và `userstoreAvailable` của `volumd` (giống `kindle::powerd_events`). Trước khi `/mnt/us` bị xuất ra PC: lưu settings, flush thư viện, đóng sách, hiện màn hình "USB". Sau khi mount lại (kiểm tra `driveModeState=0` và đọc thử thư mục): đọc lại settings, reload thư viện, import sách mới.
3. Chuyển binary, thư viện C, `Settings.toml` (nay là `titos.toml`) và `info.log` sang `/var/local/titos`. Trên `/mnt/us` chỉ để sách.
4. Khôi phục bước kiểm tra model qua `/proc/usid`. Đợt thu gọn đã bỏ bước này.

### Ngủ máy khi không có framework (đã giải quyết bằng `kaf-holder.lua`, xem `docs/services.md` mục 5)
Aristotle đọc mã firmware và thấy `powerd` chỉ nhận nút nguồn khi hai điều kiện cùng đúng:
- thuộc tính `frameworkStarted` của KAF khác 0;
- `blanket` không còn module `splash`.

Nếu đọc thuộc tính lỗi thì nút nguồn cũng bị chặn. Khi đã `stop lab126_gui`, rất có thể **nút nguồn không làm máy ngủ**, và Titos khi đó không bao giờ nhận `goingToScreenSaver`.
Script `ui-boot.sh` của Aristotle phải tự làm lại các bước framework vẫn làm: gỡ module `splash` của `blanket` và gửi `bootSplashCleanup` từ `com.lab126.hal`.
Cần đưa việc này vào `custom-mode.sh` hoặc launcher, và kiểm chứng trên KOA3.

Đo khi framework **đang chạy**: `frameworkStarted = 1`, `blanket` đang nạp `screensaver langpicker blankwindow usb` (không có `splash`).
Cần đo lại hai giá trị này **sau** `custom-mode on` (`stop lab126_gui`), rồi thử bấm nút nguồn.

### Cảm biến ánh sáng (đã dò được, đã viết code)
- Phần cứng: **hai chip Maxim MAX44009** trên bus I²C 2, địa chỉ `2-004a` (`max44009`) và `2-004b` (`max44009_1`).
  Có lẽ một chip ở mặt trước và một ở vị trí khác, chưa rõ. Thông số hiệu chuẩn nằm trong idme (`alscal1`, `alscal2`, thấy trong dmesg).
- Có ba cách đọc:
  1. **lipc** (`powerd` đã hiệu chuẩn và gộp hai chip): `lipc-get-prop com.lab126.powerd alsLux`. Lúc dò đọc ra `132`. KOReader dùng cách này.
  2. **sysfs** (giá trị thô từng chip): `/sys/devices/virtual/max44009_ctrl/dev_max44009_ctrl{,1}/max44009_lux`, cùng `max44009_lux_count` và `max44009_lux_auto_on`. Script dò mới chỉ liệt kê các file này, chưa đọc giá trị.
  3. **input**: `max44009_als` (event4) và `max44009_als1` (event5) gửi EV_ABS. Driver báo lux khoảng mỗi giây (dmesg: `report_light_level … lux=16/23`). Ngoài ra có `/dev/als` và `/dev/als1` (misc).
- **Đã viết (2026-12-03):**
  - `KindleLightSensor` (`lightsensor/kindle.rs`) đọc `alsLux` qua lipc. Nếu lipc lỗi thì lấy giá trị lớn nhất của hai chip trong sysfs. Giá trị bị chặn ở 65535 (MAX44009 đo được tới 188.000 lux). `has_lightsensor()` bật.
  - Lệnh lipc gom vào `kindle::lipc` (`get_int`, `set_int`), dùng chung cho đèn và cảm biến.
  - `KindleFrontlight` **tắt `flAuto` của `powerd` khi Titos khởi động và bật lại khi Titos thoát**, để `powerd` không giành chỉnh đèn. `contrib/titos.sh` cũng khôi phục `flAuto` phòng khi Titos bị crash hoặc bị kill.
- **Cách dùng chế độ tự động của Titos** (cơ chế gốc của Plato, không tự chạy liên tục):
  1. Trong cửa sổ đèn, ở nhiều điều kiện sáng khác nhau, chỉnh đèn cho vừa mắt rồi bấm **Save**. Mỗi preset ghi lại mức `alsLux` lúc lưu.
  2. Có từ 2 preset trở lên thì nút **Guess** trong cửa sổ đèn, và cử chỉ góc dưới trái (South West) khi đang đọc, sẽ nội suy độ sáng theo mức `alsLux` hiện tại.
- **Chưa kiểm chứng trên máy:**
  - Cách đọc `alsLux` đã chạy được trong lúc dò (ra `132`). Nhưng chưa thử Titos thật: chưa thử tắt/bật `flAuto`, và chưa xem `powerd` có tự bật lại `flAuto` sau khi máy ngủ dậy không.
  - Định dạng file sysfs `max44009_lux` chưa đọc (đường dự phòng).
- Có thể làm sau: chế độ tự động liên tục, tức là đọc `alsLux` định kỳ rồi gọi `guess_frontlight`. Hoặc thêm một công tắc để giao lại cho `flAuto` của Amazon.

### Khác
- Báo "Network is up": nghe thêm `com.lab126.wifid` (`cmStateChange`).
- Nếu cần, `EVIOCGRAB` input để framework hoặc launcher không nhận nhầm sự kiện.
- Nếu chạy bằng launcher (bước 3): launcher nhả framebuffer và input trước khi gọi `titos.sh`.
- Cơ chế "hook" của thư viện (chạy chương trình ngoài để thêm sách vào một thư mục) vẫn còn trong code nhưng không còn được dùng. Có thể bỏ nếu không cần.
- `MANUAL.md` và `NAVIGATION.md` lấy từ tài liệu của Plato, vài đoạn vẫn còn nhắc tới Kobo và PDF (`GUIDE.md` và các ảnh chụp Plato đã bỏ 2026-12-10).
