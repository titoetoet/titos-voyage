# Port Titos sang Kindle Paperwhite 12 (2024)

Repo này là bản clone của `../tito`, nhánh **`pw12`** (remote `tito` trỏ về `../tito`), để lấy
thay đổi mới bằng `git fetch tito && git merge tito/main`. Code nhận diện máy lúc chạy, nên
cùng một binary chạy được cả Oasis 3 lẫn Paperwhite 12. Cả hai đều dùng firmware hard-float
(≥ 5.16.3), nên **target build giữ nguyên** (`arm-unknown-linux-gnueabihf`, glibc 2.19), khác với
bản Oasis 2 (`../kindle2-oasis`, soft-float).

Tra cứu ngày 2026-12-12. Nguồn: KOReader `frontend/device/kindle/device.lua` (`KindlePaperWhite6`),
FBInk `fbink_device_id.c`, `eink/mtk-kindle.h`, `fbink.c` (`refresh_kindle_mtk`).
KOReader/FBInk gọi máy này là **PaperWhite 6** (codename *Sangria*, nền *Bellatrix4*).

## 1. Paperwhite 12 so với Oasis 3, nhìn từ phần mềm

| | Oasis 3 | Paperwhite 12 | Titos làm gì |
|---|---|---|---|
| SoC | i.MX7D "Zelda" | MediaTek MT8113 "Bellatrix4" | `Device::is_mtk()` |
| Màn hình | 1264×1680, 300 dpi | 7", 300 dpi, **giả định** 1264×1680 | Titos vẽ theo kích thước thật của framebuffer; `dims` dùng cho emulator, cỡ chữ tiêu đề và gợi ý ảnh nền — **cần probe** |
| EPDC | `MXCFB_SEND_UPDATE_ZELDA` (struct 88 byte) | hwtcon `MXCFB_SEND_UPDATE_MTK` (struct 96 byte, thêm `swipe_data`) | `update_kindle_mtk` trong `kindle_fb/kindle.rs` |
| REAGL | cờ `EPDC_FLAG_USE_REGAL` | không cần cờ; driver tự nâng lên REAGL nếu không tắt | lúc mở fb gửi `MXCFB_SET_UPDATE_FLAGS_MTK` = FAST_MODE (như KOReader `_MTK_ToggleFastMode(true)`) |
| Chờ update | `MXCFB_WAIT_FOR_UPDATE_COMPLETE` 0x2F | như Zelda (FBInk `wait_for_complete_kindle`) | không đổi |
| Đảo màu (night) | `EPDC_FLAG_ENABLE_INVERSION`, GCK16/GLKW16 | như Zelda (FBInk: `canHWInvert`, `hasEclipseWfm`) | không đổi |
| Touch | cyttsp5, `platform-30a30000.i2c-event` | đường dẫn thay đổi theo máy | quét capability (`scan_inputs`), bỏ fallback KOA3 |
| Nút lật trang | 104 / 109 | **không có** | `has_page_turn_buttons()` = false: ẩn menu nút |
| Gia tốc kế | bma2x2 | **không có** | `has_gyroscope()` = false: không tìm, ẩn tự xoay |
| Đèn | `lm3697-bl1` trắng + `lm3697-bl0` ấm | `fp9967-bl1` trắng + `fp9967-bl0` ấm | qua lipc powerd (`flIntensity`, `currentAmberLevel`) như cũ |
| Cảm biến sáng | 2 × MAX44009 | **không có** (chỉ bản Signature) | `has_lightsensor()` = false: ẩn "Auto brightness" |
| Pin | `max77796-battery`, `max77796-charger` | `bd71827_bat` (capacity, status) | chọn thư mục tồn tại (Titos, Settings, `power-watch.sh`) |
| Serial (ký tự 4–6 của `/proc/usid`) | 11L 0WL 0WM 0WN 0WP 0WQ | 33W 33X 346 349 3H3 3H5 3H8 3HA 3J5 3JS | `Device::detect()` |

> Máy có mã không nằm trong danh sách bị coi là Oasis 3 (sẽ gửi ioctl Zelda và **không vẽ được**):
> nếu Paperwhite của bạn có mã khác, thêm vào `PW12_CODES` trong `crates/graphics/src/device.rs`,
> hoặc tạm đặt `TITOS_MODEL=pw12` trong `system/titos.sh`.

## 2. Đã làm (nhánh `pw12`)

- `crates/graphics/src/device.rs`: `Model::KindlePaperwhite12`, `Device::detect()` (`$TITOS_MODEL` =
  `koa3`/`pw12`, rồi `/proc/usid`, mặc định Oasis 3), `marketing_name()`, `is_mtk()`; nút, gia tốc kế,
  cảm biến sáng theo model. Có test.
- `crates/platform/src/kindle_fb/`: struct + ioctl MTK (test kích thước 96 byte), `update_kindle_mtk`
  theo `refresh_kindle_mtk` của FBInk, tắt auto-REAGL lúc khởi tạo.
- `crates/platform/src/battery/kindle.rs`, `apps/settings/src/sys.rs`, `system/scripts/power-watch.sh`:
  đường dẫn pin BD71827.
- `crates/platform/src/kindle.rs`: không tìm gia tốc kế khi máy không có; không dùng đường dẫn touch của KOA3.
- Settings: tên máy theo model; ẩn "Auto brightness" khi không có cảm biến.
- `tools/probe-kindle.sh`: thêm phần dò `device`, `display`, `input`, `light`, `power`.

**Đã kiểm chứng trên PC:** `cargo test --workspace` qua (trừ 2 test font của file-manager, do thư mục
`apps/*/fonts` không có trong git), `mise run titos:build` build xong binary ARM hard-float.

**Chưa kiểm chứng (cần máy thật):** mọi thứ chạy trên Paperwhite 12.

## 3. Các bước tiếp theo — làm cùng nhau

1. **Bạn**: cho mình biết firmware (Settings → Device Options → Device Info) và 6 ký tự đầu serial.
   Jailbreak theo kindlemodding.org (trình wizard hỏi serial + firmware để chọn cách: WinterBreak,
   AdBreak…). Bật SSH (USBNetwork hoặc dropbear của Jobman/KPM, tuỳ gói jailbreak).
2. **Bạn**: `tools/probe-kindle.sh <host>`, gửi thư mục `probe/<thời điểm>/` (có serial, MAC: đừng chia sẻ công khai).
   Từ đó **mình** xác nhận: mã serial, kích thước/bpp framebuffer, tên input touch, `flMaxIntensity`
   (Titos giả định 24), pin, UDC USB, glibc / `ld-linux-armhf.so.3`.
3. **Bạn**: `mise run titos:deploy`, mở Titos; kiểm tra: màn hình vẽ đúng (không bị bóng/nhấp nháy lạ),
   chạm 4 góc đúng vị trí, đèn trắng + ấm, ngủ/thức bằng nút nguồn, pin, chế độ tối.
4. **Sau đó**: các app khác, phần USB/SSH và `custom-mode.sh` (danh sách job Amazon đo trên Oasis 3 FW 5.18.2).

## 4. Chỗ còn phụ thuộc Oasis 3 (chưa sửa, chờ probe)

- `system/scripts/usb-ssh.sh`: đường dẫn USB i.MX (`30b10000.usb`, `ci_hdrc.0`, `max77796-charger`).
  Đã có nhánh dự phòng đọc `/sys/class/udc/*/state`; phần tắt runtime PM tự bỏ qua vì không có file.
- `system/custom-mode.sh`: danh sách job upstart đo trên Oasis 3 FW 5.18.2.
- Touch: giả định panel báo toạ độ theo framebuffer dọc (như KOA3, `mirroring_scheme`). Nếu chạm bị
  lệch/ngược, sửa `should_mirror_axes` / `should_swap_axes` theo model.
- Swipe animation của MTK (`MTK_EPDC_FLAG_ENABLE_SWIPE`) chưa dùng.

## 5. Emulator

`TITOS_MODEL=pw12 mise run titos:emulator` để xem giao diện như Paperwhite 12 (không có menu nút
lật trang, tự xoay, auto brightness).

## 6. Kết quả probe trên máy (2026-12-12, `probe/20261212T084854Z/`)

Máy thử là **Paperwhite 12 Signature Edition** (có sạc không dây `idt_wireless_power`), FW **5.20.2.0.1**,
mã serial `33W` (cùng danh sách với bản thường, nên bản Signature được nhận ra qua cảm biến lúc chạy).
Jailbreak xong, SSH qua Wi-Fi (khoá `~/.ssh/kindle_ed25519`, user root).

| Hạng mục | Kết quả | Đã sửa |
|---|---|---|
| SoC / kernel | "Mediatek Cortex-A7", Linux 5.15.41-lab126, `/dev/fb0` của `14000000.hwtcon_v2` | — |
| libc | glibc 2.35, `/lib/ld-linux-armhf.so.3` (hard-float) | build 2.19 dùng được |
| Màn hình | **1272×1696**, 8 bpp, stride 1272, virtual 1272×3392, rotate 0 | `dims` = (1272, 1696) |
| Touch | event1 `pt_mt` (Parade, `platform-1001e000.i2c-event`), MT slot + tracking id + X/Y, không pressure → MultiB | quét capability đúng; **dải toạ độ X/Y chưa đọc được** (evtest hỏng, /tmp và /var/tmp noexec) |
| Nút | event0 `bd71828-pwrkey` (nút nguồn, để powerd); event2 `kindle-input-pt` ảo, khai **mọi** phím; event3 `gesture_tap` | chỉ tìm nút lật trang khi máy có |
| Gia tốc kế | `lis2du12` dạng **IIO** (accel, tap, 6d…), không phải input | chưa dùng: không tự xoay |
| Cảm biến sáng | OPT3001 (IIO, `0-0044`), powerd `alsLux` = 42, `flAuto` = 1 | `has_lightsensor()` dò `opt3001` lúc chạy; fallback sysfs IIO |
| Đèn | `fp9967-bl1` trắng, `fp9967-bl0` ấm (max 2047 ở sysfs); powerd `flMaxIntensity` = 24 | đúng giả định |
| Pin | `bd71827_bat` (capacity, status, charging), `bd71827_ac`, `Wireless` | đúng giả định |
| USB | UDC `11211000.usb` | `usb-ssh.sh` chưa sửa |
| Upstart | `x.conf`, `framework.conf`, `lab126_gui.conf`, `kmc.conf`… | `custom-mode.sh` chưa sửa |

## 7. Chạy trên máy (2026-12-12, nhánh `pw12` 5719c95, Paperwhite 12 Signature, FW 5.20.2.0.1)

Cài tay qua SSH Wi-Fi: dist vào `/var/local/titos` (`deploy/kindle-install.sh`), `custom-mode.sh`,
`kaf-holder.lua`, `progress*` vào `/mnt/us/custom`. **Chưa** cài `emergency.sh` (tự mở khi boot) và
launcher KPM: reboot là về UI Amazon.

Log: `Titos is running on a Kindle Paperwhite 12`, framebuffer 1272×1696; custom-mode tắt UI Amazon
bình thường trên 5.20.2. Người dùng thử: chạm 4 góc đúng (không cần đảo trục), vuốt lật trang, đèn
trắng + ấm, ngủ/thức bằng nút nguồn, pin — **tất cả ổn**.

Chú ý: ngay sau khi Titos mở (máy đang ở màn hình chờ), Wi-Fi rớt và phải bật lại trong Settings
của Titos; chưa rõ nguyên nhân (log không ghi). Còn lại: app khác (`apps:deploy`), tự mở khi boot
(`kindle:install` với `KINDLE_HOST` trỏ tới Paperwhite), tự xoay qua IIO, USB drive qua MTP.

### 7b. Các app và tự mở khi boot (2026-12-12)

`deploy/app-dist.sh` + `deploy/app-deploy.sh` cho cả 9 app (calculator, calendar, flashcards, audiobooks,
settings, notes, sudoku, wifi-transfer, file-manager), dedupe sau từng app (765 MB còn trống trên
/var/local); mọi binary nạp đủ thư viện (`ldd`). Rồi các bước của `kindle:install`: launcher KPM
`;kpm launch titos` (kpm.db sửa được bằng sqlite3 của FW 5.20.2, khác Oasis 2) và `/mnt/us/emergency.sh`
(`kmc.conf` của jailbreak có sẵn trên máy này). Lối thoát vẫn là `/mnt/us/DISABLE_LAUNCHER`.

Cách deploy đã dùng: **không** chạy task mise với `KINDLE_HOST` (mise.toml đặt `KINDLE_HOST = "kindle"`
trong `[env]`, có thể đè biến môi trường → cài nhầm lên Oasis 3), mà gọi thẳng các script với
`KINDLE_HOST=root@<ip>` và ssh/scp chỉ nhận khoá máy của Paperwhite. Nên thêm một Host `pw12` trong
~/.ssh/config (như `koa2`) trước khi dùng các task mise.

### 7c. Tự mở khi boot: `/etc/upstart/titos.conf` (2026-12-12)

Lần reboot đầu Titos không tự mở: `/mnt/us` (FUSE `fsp`) báo "Stale file handle" từ 16:34:18 tới
16:34:41, và `kmc.conf` chạy lúc 16:34:31 nên không thấy `emergency.sh` (log: "so uncivilized").
`;kpm launch titos` có mở Titos, nhưng sau khi UI Amazon dừng `/mnt/us` lại stale ~4 phút: Titos không
mở được thư viện, crash 3 lần → màn hình cứu hộ. Sửa:
- `system/titos.sh`: "Stale file handle" ở cuối log = chờ 5 s rồi mở lại (tối đa 5 phút), không tính crash.
- `system/upstart/titos.conf`, cài tay vào `/etc/upstart/` (`mntroot rw` … `mntroot ro`), với sự đồng ý của
  người dùng: ở `framework_ready`, chờ `/mnt/us` đọc được rồi mở `titos.sh`, một lần mỗi boot (dấu
  `/var/tmp/titos-autostarted` dùng chung với `emergency.sh`), `DISABLE_LAUNCHER` vẫn chặn. Gỡ: xoá file.
  Bản cập nhật firmware có thể xoá nó.
- SSH Wi-Fi: `usb-ssh.sh wifi on` (cờ `/var/local/usb-ssh/wifi`), titos.sh bật lại mỗi lần mở.

Reboot thử lại: Titos tự mở sau ~90 s, SSH Wi-Fi có lại, không có lỗi stale.

> Cập nhật 2026-12-19: job giờ do `autostart.sh` cài **một lần**, bật/tắt bằng file cờ
> `/var/local/titos/autostart` (§8). Đừng cài/gỡ tay bằng `mntroot rw` nữa.
>
> Cập nhật 2026-12-22: installer **không còn bật tự mở** trên Paperwhite 12 (không ghi rootfs khi chưa
> được yêu cầu); bật bằng file `TITOS_AUTOSTART_ON` ở gốc ổ Kindle, chỉ khi cắm sạc hoặc pin ≥ 30 % (§10).

## 8. Sự cố 2026-12-19: máy treo ở logo cây, không cứu được

Máy thử (Paperwhite 12 Signature, FW 5.20.2.0.1, đã jailbreak, Titos nhánh `pw12` rồi `main`, có
`/etc/upstart/titos.conf`) **không còn khởi động được**, và không có đường cứu bằng phần mềm. Người
dùng liên hệ Amazon.

### Chuyện gì đã xảy ra

1. Máy để vài ngày không dùng. Khi mở ra, màn hình nhoè: hình vẽ dở, đứng yên.
2. Tắt nguồn rồi bật lại: treo ở logo cây.
3. Sau đó tự khởi động lại liên tục: đèn xanh → cam, màn hình trắng, logo cây, lặp lại. Không có
   thanh tiến trình, không có màn hình "needs repair".

### Đã kiểm tra (từ PC, `journalctl -k`)

- Pin đầy. Cáp và cổng tốt (điện thoại cắm cùng cổng được nhận ngay).
- Qua mọi lần boot lại (giữ nguồn 40 s, 60–90 s, để lặp ~15 phút) PC **không thấy sự kiện USB nào**:
  không MTP, không fastboot, không preloader MediaTek, không cả lỗi descriptor.
- SSH Wi-Fi không lên (quét cả /24 theo host key của máy).
- Kết luận: u-boot có nạp kernel (máy vẽ lại logo, tự reboot), nhưng hệ thống chết trước khi bật USB,
  có lẽ ở bước mount/kiểm tra phân vùng hoặc upstart giai đoạn sớm. Không đọc được log nên chưa biết
  chính xác.

Cộng đồng: với Kindle MediaTek (PW5/PW11/Scribe) bị như vậy, MobileRead trả lời là không cứu được
bằng phần mềm; chỉ còn tháo eMMC ra ghi firmware trực tiếp. Không có mtkclient/BootROM, fastboot bị
khoá, UART qua USB-C (DAM, 1,8 V) chỉ cho xem log, shell bị khoá. Nguồn:
[PW11 không hiện USB](https://www.mobileread.com/forums/showthread.php?p=4538466),
[PW11 bootloop sau jailbreak](https://www.mobileread.com/forums/showthread.php?t=365418),
[TAKT – PW5 MT8113](https://kb.taktpraha.cz/projects/kindlepw5).

### Nghi vấn liên quan tới Titos (chưa kiểm chứng)

Titos chạy sau boot nên không trực tiếp làm treo boot. Nhưng chuỗi này có thể xảy ra: máy đóng băng
khi bỏ không → tắt cứng → phân vùng hỏng → boot chết ở logo.

1. **Đóng băng, màn hình nhoè**: Titos gửi ioctl thẳng tới driver hwtcon (`update_kindle_mtk`,
   `MxcfbUpdateDataMtk` 96 byte, FAST_MODE lúc mở fb). Màn hình nhoè = driver đứng giữa lúc vẽ. Có thể
   là lỗi kernel không liên quan.
2. **Ghi rootfs**: `autostart.sh` chạy `mntroot rw` → chép/xoá job → `mntroot ro` mỗi lần bật/tắt và
   mỗi lần installer chạy, và `rootfs()` nuốt mọi lỗi. Nếu `mntroot ro` thất bại (busy), rootfs mở ghi
   tới lần boot sau mà không ai biết; một lần đóng băng/tắt cứng lúc đó có thể làm hỏng rootfs.
3. **Ghi định kỳ vào `/var/local`** (`battery.log` mỗi lần ngủ/thức): tắt cứng giữa lúc ghi có thể làm
   bẩn ext3 của `/var/local`, phân vùng boot cần mount.
4. **OTA**: chưa rõ máy đã chặn OTA chưa. Một bản cập nhật Amazon áp lên rootfs đã sửa cũng có thể
   làm boot hỏng.

### Đã sửa (2026-12-19)

| # | Gì | Ở đâu |
|---|---|---|
| 1 | Không ghi rootfs khi bật/tắt "Open at startup": job cài **một lần**, đọc file cờ `/var/local/titos/autostart`; `on`/`off` chỉ tạo/xoá file cờ. rootfs chỉ bị ghi khi chưa có job, khi job là bản cũ (không đọc cờ: `off` thay nó một lần), và khi `purge`. | `system/upstart/titos.conf`, `system/scripts/autostart.sh` |
| 2 | Mỗi lần ghi rootfs đều kiểm tra: `mntroot rw` rồi xem `/proc/mounts` thật sự `rw` (không thì không ghi, và vẫn `mntroot ro` lại); xong thì `sync` + `mntroot ro`, xem lại `/proc/mounts`, thử 5 lần. Vẫn `rw`: dòng `STILL WRITABLE` trong `info.log`, file `/var/local/titos/rootfs-writable`, mã thoát 1; installer báo trên màn hình; Settings → This Kindle (dòng tóm tắt và About → "System partition") báo cho tới khi rootfs `ro` lại. | `autostart.sh`, `system/install/installer.sh`, `apps/settings` (`sys::rootfs_writable`) |
| 3 | Rà đường ioctl MTK so với FBInk `refresh_kindle_mtk` và KOReader `refresh_mtk`/`mxc_update`: struct, waveform, cờ (A2 → FORCE_MONOCHROME, dither Y4, đảo màu), `hist_*_waveform_mode`, `swipe_data` = 0, FAST_MODE **khớp**. Khác và đã sửa theo KOReader: vùng được cắt theo màn hình, vùng rộng/cao 1 px được nới thành 2 px (KOReader bỏ hẳn: "might murder some kernels"; bỏ thì đường kẻ 1 px không bao giờ hiện); update flash (FULL) chờ update trước xong rồi mới gửi, nếu update đó mới gửi chưa tới 1,5 s (KOReader chờ trước REAGL/GC16/flash; cũ hơn thì đã xong, không chờ marker driver có thể đã quên). Log: ioctl lỗi (kèm vùng, waveform, mode, cờ, marker) và mọi lần chờ ≥ 1,5 s hoặc lỗi, có thời điểm epoch. | `crates/platform/src/kindle_fb/kindle.rs` |
| 4 | Dấu "còn sống": `power-watch.sh` ghi `alive.log` lúc bắt đầu và mỗi 10 phút thức (`<epoch> alive <uptime s> <pin %> <ngày giờ>`), có `sync` (nên `info.log` cũng xuống đĩa). Uptime khớp với thời điểm trong `PRINTKBUF` của `/var/local/log/messages_*`. `battery.log` cũng `sync` sau mỗi dòng (dòng `sleep` ngay trước khi suspend). | `system/scripts/power-watch.sh` |
| 5 | OTA: Settings → This Kindle → About → "Amazon updates": `Blocked` khi không còn `/usr/bin/otaupd` và `/usr/bin/otav3` (Jobman "Disable OTA Updates" đổi thành `.bck`, `docs/00-jailbreak.md`). Chặn thì vẫn làm bằng Jobman. | `apps/settings` (`sys::ota_blocked`) |
| 7 | (2026-12-20) Serial kiểu cũ (`B0`/`90`, Voyage) bị cắt ký tự 4–6 và có thể trùng mã Paperwhite 12 (`B0133H5…` → `3H5`): máy đó sẽ nhận ioctl MTK và job upstart trên rootfs. Giờ phân biệt hai kiểu serial trước (như KOReader/FBInk), một danh sách mã cho Rust, `kindle-model.sh` và installer (test kiểm tra khớp); máy lạ không còn bị đoán là Oasis 3: Titos không chạy, UI Amazon giữ nguyên. | `crates/graphics/src/device.rs`, `system/scripts/kindle-model.sh`, `system/titos.sh`, `autostart.sh`, `installer.sh`, docs/kv/PORT.md §3 |
| 6 | Sao lưu eMMC: `tools/backup-emmc.sh <host>` đọc qua SSH từng phân vùng eMMC (`mmcblk0p*`, `mmcblk0boot0/1`; bỏ userstore > 1 GiB trừ khi `--all`), bảng GPT, layout, sha256 kiểm hai đầu, vào `backup/<thời điểm>/`. | `tools/backup-emmc.sh` |

Test trên host: `tools/test-installer.sh` thêm các trường hợp PW12 (cờ, job cũ, `purge`, `mntroot` giả
có `ro` thất bại).

### Trước khi cài Titos lên một máy MediaTek mới

1. Jailbreak, chặn OTA (Jobman), kiểm tra `ls /usr/bin/otaupd* /usr/bin/otav3*` chỉ còn `.bck`.
2. **Sao lưu eMMC ngay**: `tools/backup-emmc.sh <host>`, chép thư mục `backup/…` ra một nơi khác nữa.
3. Cài Titos (installer hoặc `mise run kindle:install`); xem Settings → This Kindle → About:
   "System partition: Read-only", "Amazon updates: Blocked".
4. Lần đóng băng sau (nếu có): trước khi tắt cứng, nếu SSH còn vào được thì lấy `alive.log`, `info.log`
   và `/var/local/log/messages_*`. Nếu không, sau khi máy lên lại: dòng cuối của `alive.log` cho biết
   máy chạy tới lúc nào; đối chiếu uptime với kernel log.

## 9. Rà soát lần cuối cả ba máy (2026-12-20)

Rà lại toàn bộ (lớp platform, framebuffer MTK so với FBInk `mtk-kindle.h`/`refresh_kindle_mtk`, script hệ
thống, build/phát hành/cập nhật). Ioctl, struct 96 byte, waveform, cờ và FAST_MODE của MTK **khớp** FBInk.
Đã sửa:

| Gì | Máy | Ở đâu |
|---|---|---|
| Thanh trạng thái của các app và Quick Panel chỉ đọc pin `max77796`: trên Paperwhite 12 luôn vẽ pin rỗng, không bao giờ "đang sạc". Giờ đọc `bd71827_bat` (cáp: `bd71827_ac`) | PW12 | `crates/ui/src/widgets.rs` |
| Ô "Auto brightness" (Quick Panel, thanh Light của reader, vuốt mép) hiện cả khi không có cảm biến sáng: `KindleFrontlight::auto()` = `None`, `set_auto` không làm gì khi không có cảm biến | PW12 thường | `crates/platform/src/frontlight/kindle.rs` |
| Ô tự xoay (Quick Panel của Titos và của app) hiện dù máy không có gia tốc kế: ẩn | PW12 | `home/widgets.rs`, `ui/quick_panel.rs` |
| Khoá cảm ứng mở bằng "giữ hai nút lật trang": máy không có nút thì chỉ ngủ/thức mới mở được. Ẩn ô và mục "Lock screen", không bao giờ khoá | PW12 | `touch_lock.rs`, `reader/chrome.rs` |
| Settings → Reading: ẩn các dòng nút lật trang và lựa chọn "Auto" của màn hình | PW12 | `apps/settings/src/app/pages.rs` |
| "System partition: writable" không bao giờ mất sau khi khởi động lại: Settings xoá `rootfs-writable` khi `/proc/mounts` báo `ro` | PW12 | `apps/settings/src/sys.rs` |
| `kaf-holder.lua` (giữ `frameworkStarted`, cần cho nút nguồn) chạy từ `/mnt/us` đúng lúc nó có thể stale: chép sang tmpfs trước khi dừng GUI; log không ghi được thì holder vẫn chạy | PW12 | `system/custom-mode.sh` |
| Đường về UI Amazon (`custom-mode.sh off`) chờ `/mnt/us` đọc được (tối đa 5 phút) | PW12 | `titos.sh`, `app-launcher.sh` |
| SSH Wi-Fi: không mở cổng khi dropbear key-only của Titos không chạy được (dropbear đang nghe có thể nhận mật khẩu); lúc boot chờ `/mnt/us` tới 5 phút thay vì 40 s | tất cả, nhất là PW12 | `system/scripts/usb-ssh.sh` |
| Nút Eject của màn hình USB drive đọc `event8` (gia tốc kế trên Oasis 2): tìm `cyttsp5_mt` theo tên | KOA2 | `system/scripts/usb-ssh.sh` |
| `unset IFS` trong launcher của các app (`;kpm launch <app>`; awk của BusyBox crash) | tất cả | `system/app-launcher.sh` |
| Installer chọn gói theo ABI của firmware (`/lib/ld-linux-armhf.so.3` hay `ld-linux.so.3`), model chỉ để từ chối máy lạ | KOA3/KOA2 firmware khác thường | `system/install/installer.sh`, test |
| Test `letter_spaced_words_stay_whole` cần file hyphenation tải về: bỏ qua phần đó khi không có | — | `crates/document/tests/book.rs` |

**Chưa làm (ghi lại):** tự xoay qua IIO (`lis2du12`); `usb-ssh.sh` vẽ nút Eject theo panel 1264×1680
(Paperwhite không có USB drive nên không dùng); lần đầu cài chỉ kiểm tra sha256 từ `latest.json` (chưa
kiểm chữ ký minisign như bản cập nhật); rollback không chạy lại `kindle-setup.sh` của bản cũ; trên
Oasis 2, `kpm-app.sh add` không ghi được `kpm.db` (STRICT) — vô hại. **Chưa kiểm chứng trên máy thật**:
mọi thay đổi trên chỉ test trên PC (`cargo test --workspace`, `tools/test-installer.sh`, `tools/test-titos-sh.sh`).

## 10. Rà soát các script cứu hộ (2026-12-22)

Nhánh `claude/audit-device-recovery`: đóng các đường khiến máy của người dùng bị kẹt. Tất cả chỉ test
trên PC (`tools/test-titos-sh.sh`, `tools/test-installer.sh`, shellcheck); **chưa có gì được kiểm trên
máy thật**, danh sách cần thử ở cuối mục.

| # | Gì | Máy | Ở đâu |
|---|---|---|---|
| 1 | Rollback bản cập nhật không còn cần "crash nhanh": mỗi lần mở một bản chưa xác nhận (`.update-pending`) được đếm trong `.update-starts` (trên `/var/local`, qua cả reboot); lần hỏng thứ hai (crash, treo quá 180 s chưa vẽ khung đầu, bị tắt nguồn) thì trả bản cũ. Màn hình cứu hộ: 3 lần chạy liên tiếp crash trong 120 s đầu (theo uptime), không phải "3 lần trong 60 s" | tất cả | `system/titos.sh`, `docs/titos/UPDATE.md` |
| 2 | Đường về UI Amazon không còn phụ thuộc `/mnt/us/custom` (người dùng xoá được qua USB; stale trên PW12): dùng bản `scripts/kindle/custom-mode.sh` trong thư mục Titos, dựng lại `/mnt/us/custom` bằng `kindle-setup.sh`; `off` thiếu hoặc lỗi thì thử lại, UI Amazon vẫn không lên thì **reboot** (`.amazon-ui-once` để lần boot đó Titos không tự mở) | tất cả, nhất là PW12 | `titos.sh`, `system/app-launcher.sh` |
| 3 | Installer **không bật tự mở trên Paperwhite 12** nữa (không `mntroot rw`): Titos mở từ Library; hướng dẫn nằm trong `documents/Titos - open at startup.txt`. Bật/tắt theo yêu cầu: file (hoặc thư mục) `TITOS_AUTOSTART_ON` / `TITOS_AUTOSTART_OFF` ở gốc ổ Kindle, `titos.sh` đọc ở lần mở kế, xoá file, ghi kết quả vào trang đó. `autostart.sh` chỉ ghi rootfs khi **cắm sạc hoặc pin ≥ 30 %** (không đọc được pin = không ghi), không đủ thì mã thoát 3 và không đổi gì (file yêu cầu được giữ). Oasis 2/3 như cũ. Settings **vẫn chưa có công tắc** "Open at startup" (chỉ có `sys::set_autostart`) | PW12 | `system/install/installer.sh`, `system/scripts/autostart.sh`, `titos.sh` |
| 3 | Job upstart: chờ `/mnt/us` 3 phút mà vẫn không đọc được thì **không mở Titos** (trước đây `DISABLE_LAUNCHER` không thấy được bị coi là không có). Job đã cài trên máy **không được thay** (không ghi rootfs vì việc này): chỉ `autostart.sh purge` rồi `on` mới mang bản mới | PW12 | `system/upstart/titos.conf` |
| 4 | Launcher của app chờ Titos thoát có giới hạn (KILL ở 20 s, bỏ ở 25 s) và xoá `/tmp/titos_deploy` khi bỏ | tất cả | `app-launcher.sh` |
| 5 | Kiểm chỗ trống trước khi cập nhật chỉ tính phần `.prev` thật sự giải phóng (file không còn hard link ngoài `.prev`); đủ chỗ thì giải nén trước, `.prev` giữ tới khi gói đã bung | tất cả | `system/scripts/install-update.sh` |
| 6 | Lần cài đầu: chỉ https (`--proto =https --proto-redir =https`), từ chối địa chỉ release hoặc URL gói trong manifest không phải https. Kiểm chữ ký minisign ở lần cài đầu: chưa làm, cần gì ghi ở `docs/titos/INSTALL.md` §3b | tất cả | `installer.sh` |
| 7 | `usb-ssh.log` giữ dưới 64 KB (quá thì còn 32 KB cuối), như `battery.log` | tất cả | `system/scripts/usb-ssh.sh` |
| 8 | Gỡ hẳn: `installer.sh purge`, yêu cầu bằng file `TITOS_UNINSTALL` ở gốc ổ Kindle rồi bấm "Titos" trong Library hoặc `;kpm uninstall titos`. Lưu dữ liệu người dùng vào `/mnt/us/titos-uninstall-<ngày>.tar.gz` (đọc lại trước khi xoá), `autostart.sh purge` (PW12: gỡ job khỏi rootfs, cần sạc), rồi xoá thư mục Titos và các app. Chi tiết: `INSTALL.md` §2b | tất cả | `installer.sh`, `system/install/kpm/uninstall.sh`, `system/install/Titos.sh` |

Sau lần rà soát độc lập (cùng ngày), sửa thêm:

| Gì | Máy | Ở đâu |
|---|---|---|
| Bản cập nhật chưa xác nhận bị kill theo **sự im lặng**, không theo thời gian tới khung hình đầu: Titos ghi `/tmp/titos_starting` giữa các bước chậm lúc mở (đầu `run()`, sau khi dựng context, sau khi bật Wi-Fi; import sách chạy ở luồng riêng sau khung hình đầu nên không tính vào), chỉ khi còn `.update-pending`, từ chính luồng đang mở Titos; `titos.sh` kill khi file đó không đổi 180 s (đếm bằng vòng lặp của nó, không theo đồng hồ) hoặc sau 900 s. Trước đó một bản tốt import vài trăm cuốn sách trước khung hình đầu bị kill hai lần rồi bị trả về bản cũ | tất cả | `apps/home/src/update.rs` (`still_starting`), `app.rs`, `system/titos.sh` |
| Cổng nguồn trước khi ghi rootfs chỉ tính `online` của nút sạc (`type` Mains/USB/Wireless); `bd71827_bat/online` = 1 (có pin) không còn mở cổng | PW12 | `autostart.sh` |
| Tín hiệu TERM/HUP/INT giữa `mntroot rw` và `mntroot ro`: trap, `mntroot ro` (có kiểm tra) rồi mới thoát | PW12 | `autostart.sh` |
| `custom-mode.sh off` trả 0 mà job `lab126_gui` không chạy ("không có gì để bật lại"): không còn coi là xong; thử bản của Titos, rồi reboot | tất cả | `titos.sh`, `app-launcher.sh` |
| Chỉ reboot khi ghi được `.amazon-ui-once`; không ghi được thì không reboot, ghi log | tất cả | `titos.sh`, `app-launcher.sh` |
| `.amazon-ui-once` chỉ chặn lần mở **do máy tự mở** (`emergency.sh` và job upstart truyền `TITOS_AUTOSTARTED=1`); người dùng bấm thì xoá dấu và mở. Autostarter cũ chưa truyền biến (job upstart đã cài trên PW12, `emergency.sh` nguyên file cũ): vẫn theo "10 phút đầu sau boot", và chỉ khi tự mở đang bật | tất cả, nhất là PW12 | `titos.sh`, `system/emergency.sh`, `system/upstart/titos.conf` |
| Bản dự phòng `scripts/kindle/custom-mode.sh` lấy `kaf-holder.lua` cạnh nó khi `/mnt/us/custom` không có (không có holder thì nút nguồn không đưa máy vào sleep) | tất cả | `system/custom-mode.sh` |
| File `TITOS_AUTOSTART_*` không xoá được: chỉ trả lời một lần (`.autostart-asked`) | tất cả | `titos.sh` |
| `;kpm uninstall titos` với purge bị từ chối: vẫn tắt tự mở, bỏ mục Library, và nói rõ Titos còn | tất cả | `system/install/kpm/uninstall.sh` |
| Purge: `tar -cf - \| gzip` và `gzip -dc \| tar -tf -` thay cho `tar -z`; purge bị từ chối không để lại file `titos-uninstall-*`; trang Library nói `ai.toml` không được lưu; xoá `custom-mode.log` | tất cả | `installer.sh` |
| `: > file` thay bằng `echo > file` ở những chỗ có kiểm tra lỗi: redirect lỗi trên builtin đặc biệt làm **cả script thoát** (BusyBox ash 1.36 và bash đều vậy, thử trên PC) | tất cả | `titos.sh`, `app-launcher.sh`, `autostart.sh` |

Đã chạy cả hai bộ test dưới **BusyBox ash 1.36.1** của PC (`/usr/lib/initcpio/busybox` làm `sh`): đạt hết.
`tools/test-titos-sh.sh` còn đạt với awk/sed/grep/tail/tar/gzip/stat/sort… của BusyBox đó. BusyBox trên
Kindle cũ hơn, nên vẫn phải thử trên máy.

Máy Paperwhite 12 **đã cài từ trước** (job đã có, cờ `autostart` đang bật) không đổi gì: vẫn tự mở, và
vẫn chạy job cũ (không có kiểm tra "`/mnt/us` không đọc được thì thôi", không truyền `TITOS_AUTOSTARTED`).

### Phải thử trên máy thật

**Paperwhite 12 — làm trước, có người theo dõi, trước mọi thứ khác**
1. Chỉ đọc, chưa cài gì: `for d in /sys/class/power_supply/*; do echo "$d: type=$(cat $d/type) online=$(cat $d/online 2>/dev/null) status=$(cat $d/status 2>/dev/null) capacity=$(cat $d/capacity 2>/dev/null)"; done`,
   làm ba lần: rút cáp, cắm sạc, đặt lên sạc không dây (nếu có). Phải thấy: nút pin có `type` = `Battery`
   (hoặc tên có "bat"); nút sạc `type` `Mains`/`USB…`/`Wireless`, `online` = 0 khi rút và 1 khi cắm. Nếu
   một nút **không phải sạc** có `type` Mains/USB/Wireless và `online` = 1 khi rút cáp: **dừng**, cổng
   nguồn sai, không được chạy `autostart.sh on`/`purge`.
2. `grep " / " /proc/mounts` (phải `ro`) và `ls /etc/upstart/titos.conf` trước khi làm gì.
3. Sao lưu eMMC (`tools/backup-emmc.sh`, §8) trước lần `autostart.sh on` đầu tiên.
4. Lần `TITOS_AUTOSTART_ON` đầu: cắm sạc, pin > 50 %, có SSH mở sẵn để xem `info.log` và `/proc/mounts`
   ngay sau đó (`ro`, không có `rootfs-writable`). Không tắt nguồn trong lúc đó.

**Paperwhite 12 — sau đó**
- Cài mới bằng installer: không có `/etc/upstart/titos.conf`, `/proc/mounts` vẫn `ro`, Library có "Titos -
  open at startup", Titos mở từ Library; reboot: UI Amazon, không tự mở.
- `TITOS_AUTOSTART_ON` tạo qua MTP (file rỗng và thư mục; máy tính có tạo được file rỗng không), pin
  < 30 % không sạc: không ghi, file còn, trang trong Library nói cắm sạc. Cắm sạc: job được cài, `ro`
  lại, reboot thì tự mở.
- `TITOS_AUTOSTART_OFF`: cờ mất, job còn, reboot không tự mở.
- Job mới với `/mnt/us` stale quá 3 phút (thử bằng một bản sao chạy tay, không sửa job trên rootfs).
- Xoá `/mnt/us/custom` qua MTP rồi mở Titos và chọn "Amazon UI": về được; ngủ/thức bằng nút nguồn vẫn
  được khi app mở từ UI Amazon với `custom` đã xoá (holder lấy từ `scripts/kindle/`).
- `custom-mode.sh off` lỗi → reboot về UI Amazon; tự mở tắt: lần bấm "Titos" đầu tiên sau đó **mở được**;
  tự mở bật với job mới: lần tự mở ở boot đó bị bỏ, bấm tay thì mở.
- Cập nhật khi vừa chép vài trăm cuốn sách: không bị kill ở 180 s, `info.log` không có "no sign of life";
  bản treo thật vẫn bị kill và trả bản cũ sau hai lần.
- `purge` khi job đang có: pin thấp → từ chối, không còn file `titos-uninstall-*`; cắm sạc → job mất,
  `/proc/mounts` `ro`, thư mục mất, file `titos-uninstall-*.tar.gz` đọc được trên máy tính.

**Oasis 3**
- Cài mới: vẫn tự mở (khối trong `/mnt/us/emergency.sh`); `titos-autostart.sh` mới có `TITOS_AUTOSTARTED`.
- Cập nhật sang một bản treo trước Home / bị giữ nguồn hai lần: lần mở thứ ba là bản cũ. Bản crash sau
  ~25 s: tới màn hình cứu hộ sau 3 lần. Bản tốt với import lâu: không bị kill.
- Xoá thư mục `custom` qua USB drive, rồi "Amazon UI" trong menu: về được, `custom` được dựng lại lần mở
  sau; `;kpm launch notes` lúc `custom` đã xoá: nút nguồn vẫn sleep được.
- Sau một lần reboot do đường về UI Amazon hỏng: boot đó ở lại UI Amazon; bấm "Titos" thì mở ngay.
- App mở bằng `;kpm launch notes` khi Titos treo (SIGSTOP): launcher bỏ sau 25 s, không còn `/tmp/titos_deploy`.
- `/var/local` gần đầy + `.prev` toàn hard link: cập nhật từ chối, `.prev` còn.
- Installer qua Wi-Fi thật: `curl` của firmware nhận `--proto-redir` và theo được redirect https của
  GitHub Releases.
- `usb-ssh.log` > 64 KB bị cắt khi Titos mở (`tail -c`, `sed 1d` của BusyBox trên máy).
- `purge`: `tar -cf - | gzip`, `gzip -dc | tar -tf -` liệt kê thư mục có `/` cuối (BusyBox 1.36 trên PC:
  có; nếu trên máy không, bước đếm file sẽ từ chối: an toàn nhưng không gỡ được); `find … ! -type d`;
  `kpm-app.sh remove` gỡ các gói kpm local; `;kpm upgrade` **không** gọi `uninstall.sh`.
- ash trên máy (cũ hơn 1.36): `wait PID` trong `run_titos` khi tiến trình canh thoát trước; `kill` tiến
  trình canh (subshell) rồi `wait` nó; `trap … TERM HUP INT` trong `autostart.sh` chạy sau khi lệnh đang
  chạy (`mntroot`, `cp`) xong; `read -r x < file` trong subshell có stdout/stderr về `/dev/null`.

**Oasis 2**
- Như Oasis 3 cho cài mới, rollback, đường về UI Amazon và `purge`; thêm: `curl`, `tar`, `gzip`, `stat -c`
  của firmware 5.16.2.1.1 (cũ hơn) nhận các tuỳ chọn trên; `kpm.db` STRICT nên `kpm-app.sh remove` sẽ lỗi
  (bỏ qua, bản ghi kpm local của các app còn lại trong `kpm.db`); gói soft-float vẫn được chọn.
