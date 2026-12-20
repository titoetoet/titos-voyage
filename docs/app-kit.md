# Bộ khung chung cho các app trên crate ui

> 2026-12-06: bộ khung nằm ở `crates/ui` (trước là `titos-core`); xem `docs/restructure.md`.

Phân tích ngày 2026-12-06. Các app (Notes, Calculator, Settings, Flashcards, File Manager,
Sudoku, Audiobooks, Wi‑Fi Transfer) không còn mở từ Home của Titos nữa, nhưng vẫn là một
hệ sinh thái: cùng build trên crate `ui`, cùng màn hình, cùng status bar, cùng cách chạy
(`<app>.sh`, custom mode, powerd). Tài liệu này ghi lại cái gì đang bị chép qua lại giữa
các app, cái gì đã gom vào crate `ui`, và thứ tự gom tiếp.

## 1. Hiện trạng

| App | src (dòng) | bin/ (main Kindle + emulator) | ui.rs riêng | kbd.rs riêng | icon |
|---|---:|---:|---:|---:|---:|
| Notes | 4566 | 308 | 167 | 220 | 24 |
| Settings | 3975 | 312 | 49 | 220 | 49 |
| Audiobooks | 3353 | 381 | – | – | 27 |
| File Manager | 3144 | 298 | 49 | 216 | 42 |
| Flashcards | 1811 | 309 | – | – | 24 |
| Calculator | 1457 | 291 | 173 (bản chép cả bộ vẽ) | – | 4 |
| Sudoku | 1282 | 292 | 173 (bản chép cả bộ vẽ) | – | 7 |
| Wi‑Fi Transfer | 1218 | 300 | – | – | 13 |

Đã chung từ trước (`ui::widgets`, `ui::emulator`, `kindle::cached_inputs`):
cỡ chữ/px theo DPI, vẽ chữ, icon, đường kẻ, hộp bo góc, **status bar**, now playing,
trạng thái SSH; emulator SDL + script headless.

### Những thứ mỗi app tự làm lại

1. **Header (topbar dưới status bar)**: 8 cách vẽ khác nhau.
   - Cao 110 (Notes, Calculator, Sudoku), 128 (Settings), 132 (File Manager, Wi‑Fi Transfer),
     150 (Flashcards, giống Feeds của Titos), 160 (Audiobooks).
   - Tiêu đề bold 98 / 104 / 120 / serif bold 104; icon 54–70; lề 34 / 40 / 48.
   - Đường kẻ dưới: xám mảnh thụt lề (Notes, Calculator, Sudoku, như Titos Home), xám mảnh
     tràn viền (Settings, Audiobooks), đen 3 px (File Manager, Wi‑Fi Transfer).
   - Nút trái: home (thoát app), mũi tên (lùi), logo (Flashcards), mũi tên cả ở trang
     đầu (Settings).
   - Mỗi app tự tính vị trí nút ở 2–4 chỗ (vẽ, bấm, refresh, neo menu): dễ lệch nhau.
2. **Đọc pin/Wi‑Fi cho status bar**: 7 app tự đọc sysfs (`max77796-battery`,
   `wlan0/operstate`), mỗi app một kiểu (có app không biết đang sạc).
3. **Hàm vẽ phụ**: `draw_label`, `draw_centered`, `wrap_words` chép ở 5 app;
   Calculator và Sudoku còn chép cả bộ vẽ (px, metrics, draw_text, draw_icon với icon ở
   `assets/icons/<tên>.svg` thay vì `icons/ui-<tên>.svg`).
4. **Vòng lặp main** (`src/bin/<app>.rs` ~170 dòng và `<app>-emulator.rs` ~140 dòng,
   `runtime.rs` ~55 dòng): giống nhau gần hết. Mở framebuffer, xoay về 0, pin, input,
   luồng sự kiện (cảm ứng, lipc, SIGTERM, đồng hồ 60 s), sleep screen, USB drive mode
   (`/tmp/<app>_userstore`), trace, dọn `lipc-wait-event`. Emulator: SDL, phím tắt,
   script. Mỗi app chỉ khác tên, thư mục dữ liệu và vài sự kiện riêng.
   **≈ 2 500 dòng lặp lại**, và một bản sửa lỗi (ví dụ USB, sleep) phải chép 8 lần.
5. **Bàn phím ảo** `kbd.rs`: Notes, Settings, File Manager (giống nhau 98 %).
6. **Popup menu, hộp xác nhận, ô nhập**: mỗi app một `struct Popup`/`Menu`/`Confirm`/
   `Dialog`/`Field` riêng.
7. **Icon**: mỗi app một bộ; `ui-home.svg` có **3 phiên bản khác nhau** giữa các app.
8. **Đóng gói**: `build.rs`, `build.sh` giống hệt; `dist.sh`, `run-emulator.sh`, launcher
   `<app>.sh` và ~60 dòng task mise mỗi app chỉ khác tên. `dist/` mỗi app 9–16 MB vì
   chép lại font và thư viện của Titos (deploy dùng `kindle:dedupe` để nối hard-link).

## 2. Đã làm (2026-12-06): header chung

Trong `ui::widgets`:

- `Header`: nút trái (`home` = thoát app, `arrow-left` = lùi, `close` = huỷ chọn), tiêu đề
  + phụ đề xám, bên phải là `HeaderItem::Icon`, `Badge` (icon có số), `Chip` (DEG/RAD,
  mức Sudoku), `Tab` (Review/Decks/Stats). Một giá trị dựng từ trạng thái app, dùng
  cho cả `layout`, `hit`, `hit_rect` (refresh, neo menu) và `draw`: không còn lệch.
  `pressed` vẽ nút đảo màu khi ngón tay đang đặt.
- Chuẩn chung (theo Home của Titos): cao `HEADER_HEIGHT` = 132, lề 40, icon 58 trong nút
  100, tiêu đề sans bold 98, phụ đề 62 xám, kẻ xám 2 px thụt lề.
- `Status::now()`: thời gian, pin (cả trạng thái sạc), Wi‑Fi cho status bar.
- `draw_label`, `draw_centered`, `wrap_words`, `draw_badge`.

Cả 8 app đã chuyển sang (bớt ~450 dòng): home = thoát app, mũi tên = lùi (Settings trang
đầu, Flashcards, Player/Import của Audiobooks giờ theo quy ước này). Calculator và Sudoku
bỏ bộ vẽ chép riêng, icon chuyển từ `assets/icons/<tên>.svg` sang `icons/ui-<tên>.svg`
(thư mục `/var/local/{calculator,sudoku}/assets` cũ trên máy thừa, xoá tay được).

Đã gom nốt (2026-12-06):
- `Status::now()` theo giờ 12/24 của người dùng: `ui::time_format()` đọc
  `home.time-format` trong `titos.toml` của Titos (`/var/local/titos/titos.toml`, hoặc `$TITOS_SETTINGS`;
  emulator: `apps/home/emulator-data/titos.toml`) mỗi lần vẽ, không có thì 24 giờ. Settings lưu ngay khi bật/tắt
  "24-hour clock" nên status bar đổi liền; emulator của Settings đặt `TITOS_SETTINGS` vào
  `settings-data/titos.toml`. `Status::time_format` giờ là `Cow<str>`.
- Wi‑Fi ba trạng thái: `wlan0` up = đã nối, có `wlan0` mà chưa up = bật nhưng chưa nối (icon
  `wifi-off`), không có `wlan0` = tắt (không vẽ). Settings bỏ status bar riêng (cùng
  `status_battery`, `sys::wifi_status_cached`), dùng `Status::now()` như mọi app.
- Calculator: **không** thêm lại ngày tháng cạnh giờ. Status bar giống nhau ở mọi màn hình
  (như Titos); ngày xem ở Settings → Date & time hoặc Home dạng dashboard.

Còn lệch:
- Home và Feeds của Titos vẫn vẽ header riêng (không có nút trái).

## 3. Gom tiếp (đề xuất, theo thứ tự lợi ích)

1. ✅ **App shell** (`ui::app`, 2026-12-06): trait `App: View` (`name`, `on_quit`
   để lưu, `on_sleep`, `on_wake`, `render_sleep` mặc định là màn hình ngủ chung) và
   `run_kindle(&SPEC, |context, hub| …)` / `run_emulator(&SPEC, …)` thay cho các file
   `bin/` và `runtime.rs`. `AppSpec { id, name, userstore }`: `id` cho ra `<ID>_TRACE`,
   `<ID>_SCRIPT`, `/tmp/<id>_userstore`; `Userstore::Stay` (Calculator, Sudoku),
   `Quit` (File Manager, Wi‑Fi Transfer), `Restart` (Notes, Settings, Flashcards: launcher
   chờ `/mnt/us` rồi mở lại). Main của mỗi app còn ~15 dòng. Audiobooks giữ vòng lặp
   Kindle riêng vì chế độ phát nền, nhưng dùng `build_context`, `dispatch` và emulator chung.
2. ✅ **Bộ icon chung** (2026-12-06): `assets/icons/ui-*.svg` là bộ duy nhất (146 icon).
   Icon trùng tên mà khác hình thì theo kiểu của Titos; icon Titos không có thì lấy bản
   nhiều app dùng nhất. Các app không còn thư mục `icons/`: `deploy/app-dist.sh` chép bộ của Titos,
   emulator (feature `emulator`) tự tìm ở `assets/icons` khi thư mục chạy không có. Nút
   home ở header các app là `home-o` (bản viền của Titos); `home` là bản tô đặc của thanh dưới.
3. ✅ **Bàn phím** (`ui::kbd`, 2026-12-06): lấy bản của Notes làm gốc, bỏ 3 bản
   `kbd.rs`. Bỏ thanh kéo phía trên (trùng với phím ẩn, thêm ~48 px cho nội dung). Cấu hình khi
   dựng: `Mode::{Text, Name, Url, Number}` (hai phím sau `m`: `,.` / `_.` / `/.`, hoặc mở
   thẳng lớp số), `Enter::{Newline, Search, Label("Join")}` cho phím Return,
   `with_telex(on)` thêm phím quả cầu. Giữ phím xoá thì xoá liên tục (luồng gửi
   `Event::Keyboard(Delete)` mỗi 180 ms, dừng ở `release()` khi nhấc tay); giữ phím khác = chạm.
   Telex chuyển vào `ui::telex` (`insert` dùng chung). Notes: Text + Telex, Return là
   xuống dòng (soạn) hoặc kính lúp (tìm). Settings: Name, "Next" → "Join" ở trang nối Wi‑Fi.
   File Manager: Name + Telex (ghi `telex=` trong prefs), kính lúp khi tìm, "Done" trong hộp
   tên. Ô nhập của Titos (`view/keyboard.rs`: ô tìm ở Home, Reader, Add Feed) cũng dùng `Kbd`,
   bọc trong một View con. 2026-12-10: giao diện kiểu bàn phím Kindle (phím trắng trên nền
   xám, phím chức năng sẫm hơn) và một dải gợi ý ở trên: mũi tên con trỏ, 3 từ, phím ẩn.
   Gợi ý Anh–Việt từ `ui::suggest` (`assets/suggest/{en,vi}.txt`, làm bằng
   `tools/make-suggest-words.py` từ từ điển Anh–Việt StarDict): app gọi `with_suggestions()`,
   báo chữ trước con trỏ bằng `set_word`, nhận `Out::Suggestion(word)` rồi thay chữ đó
   (`kbd::put_suggestion`, `TextField::put_word`). Có ở Titos (ô nhập, Global Search) và Notes;
   Settings, File Manager (tên, địa chỉ) không có. Bố cục JSON `keyboard-layouts/` của Plato đã gỡ.
4. ✅ **Popup menu, hộp xác nhận, ô nhập** (`ui::overlay`, re-export trong `ui`,
   2026-12-06): theo kiểu của File Manager (thẻ trắng viền đen có bóng; menu có icon, dấu tick,
   mục mờ khi tắt, đảo màu khi đang bấm; Cancel viền, OK tô đen). App giữ `Option<Menu<A>>` /
   `Option<Dialog<A>>` (`A` là kiểu action của app), hỏi `hit()` khi chạm, `press()`/`release()`
   khi đặt/nhấc ngón tay, `render()` ở cuối.
   - `Menu::new(items, anchor, bounds, fonts)`: rộng theo chữ, căn phải với nút mở, tự lật
     lên trên khi bên dưới không đủ chỗ; `.above(anchor)` cho thanh ở đáy. `MenuItem::new(label,
     action).icon(..).checked(..).enabled(..)`.
   - `Dialog::new(title, message, ok, action)`, có thể kèm `field: Some(TextField)` và `error`;
     `Place::Center(body)` hoặc `Place::Above(rect, kbd_top)`.
   - `TextField`: con trỏ tính theo ký tự, `insert(c, telex)`, cuộn ngang để con trỏ luôn thấy,
     `render(.., focused, secret)`.
   Notes (menu ⋮/thẻ/bộ lọc, hộp Move/Delete), Settings (hộp xác nhận, ô tên mạng/mật khẩu: giờ
   có con trỏ, ← → dùng được), File Manager (menu, hộp tên/xoá), Flashcards, Audiobooks (menu)
   đã chuyển. Còn riêng: ô tìm hình viên thuốc của File Manager và ô tìm của Notes (dùng `Editor`).
5. ✅ **Hàng danh sách** (`ui::list`, re-export trong `ui`, 2026-12-06): theo kiểu của
   Settings. `ListRow::new(title)` + `.icon(..)` / `.lead(Lead::Slot)` (chỗ trống cho app tự vẽ:
   icon file có nhãn PDF của File Manager), `.subtitle(..)` xám, `.value(..)` bên phải (xám khi có
   chevron hay control), `.chevron()`, `.control(Control::{Switch, Radio, Check, Box, Icon})`,
   `.regular()` (tiêu đề thường: lựa chọn, dòng nhãn/giá trị), `.size(RowSize::{Small, Normal, Big})`,
   `.dim(..)`, `.highlight(..)` (thẻ xám khi chọn/đang mở, không kẻ), `.separator(Separator::{Text,
   Full, None})`, `.margin(..)`, `.styles(..)` (serif của Audiobooks). Icon thẳng lề với icon của
   header (lề 40), chữ ở lề + 112; cao 136 / 164 (có phụ đề) / 180 (Big) / 84 (Small).
   `layout(r)` cho vùng bấm của control: có cả chevron thì control nằm sau một vạch đứng, chạm
   vào đó là chọn, chạm chỗ khác là mở. Kèm `draw_switch`, `draw_radio`, `draw_check`,
   `draw_checkbox`, `draw_section`.
   Settings (Nav/Toggle/Radio/Info/Section; còn riêng: thanh trượt, mạng Wi‑Fi có vạch sóng, thẻ
   mạng đang nối, ảnh ngủ có ảnh thu nhỏ, bộ nhớ), File Manager (hàng danh sách, dấu chọn tròn,
   các dòng chi tiết trong sheet là `RowSize::Small`), Audiobooks (hàng Import: thư mục có chevron
   + ô chọn sau vạch đứng, file có phụ đề) đã chuyển. Còn riêng: hàng sách có bìa và hàng chương
   có số của Audiobooks (không phải kiểu danh sách chung).
6. ✅ **Đóng gói** (2026-12-06): một bộ script cho cả 8 app, khác biệt nằm ở `<app>/contrib/app.conf`
   (biến shell: `NAME`, `ABOUT`, `FALLBACK` font dự phòng, `EXTRA` tệp kèm, `LIGHT`, `RETURN`,
   `KPM` mục trong UI Amazon, `TITOS_APP` launcher trong menu Applications của Titos, `CLEANUP`).
   - `deploy/app-dist.sh [--build] <app>` thay `build.sh` + `dist.sh` của từng app (đã xoá):
     cross-compile, rồi `dist/` = binary, `app.toml`, license, lib/font/icon chép từ Titos, launcher.
     Mọi thứ đều **chép**, không link: script tự dừng nếu `find dist -type l` còn gì. Vì thế
     Calculator, Sudoku, Wi‑Fi Transfer bỏ link `dist/scripts → ../titos/scripts`: status bar
     (`ui::usb_ssh_says_on`) tự tìm `/var/local/titos/scripts/usb-ssh.sh` khi cạnh nó không có
     (trước đó 5 app kia không bao giờ hiện icon SSH).
   - Launcher `<app>.sh` sinh từ `system/app-launcher.sh` (bỏ 7 bản `contrib/<app>.sh`). Bản mẫu
     gộp chỗ tốt của các bản đã lệch nhau: `--from-titos`; từ chối chạy khi titos.sh đang chạy app
     khác (của Settings); dọn `lipc-wait-event` bằng `pidof` + cmdline + `kill -9` (bản `pgrep -f
     'a(b|c)'` cũ không khớp gì trên BusyBox); chờ `/mnt/us` bằng màn hình `usb-ssh.sh wait` (chạm
     để chuyển cáp về SSH). Móc riêng từng app: `contrib/launcher-prestart.sh` /
     `launcher-poststop.sh` chèn vào trước/sau khi chạy (Notes: chuyển ghi chú cũ; Wi‑Fi Transfer:
     mở/đóng cổng 8080). Audiobooks giữ launcher riêng (`contrib/audiobooks.sh`: phát nền).
   - `deploy/app-deploy.sh <app>` thay ~25 dòng shell mỗi task deploy: cài qua
     `deploy/kindle-install.sh` (như Titos và Notes: dàn ở /var/tmp, không bao giờ trộn hai bản),
     chờ Titos lên lại, dọn `CLEANUP`, chép `titos-app.sh` (`TITOS_APP`) và gói kpm (`KPM`).
     `kindle:dedupe` vẫn chạy sau mỗi deploy (`depends_post`).
   - `mise.toml`: mỗi app cùng 7 task (`test`, `emulator`, `build`, `dist`, `deploy`, `run`, `log`),
     mẫu ghi ở đầu phần "Các app trên crate ui"; bỏ các biến `KINDLE_<APP>_DIR` (luôn là
     `/var/local/<app>`).

7. ✅ **Quick Panel** (`ui::quick_panel`, 2026-12-06): bảng kéo xuống từ status bar, giống nhau ở
   Home và cả 8 app. Mở bằng chạm vào status bar (pin, đèn, phần "đang phát" ở giữa) hoặc vuốt xuống
   từ status bar; chạm ra ngoài, vuốt lên, Back hay chạm tay nắm để đóng.
   - `QuickPanel` là một component (trạng thái + vẽ + hit-test), không phải View: `finger(..)` và
     `gesture(..)` trả về `Response { captured, redraw, actions }`. Nó tự đặt đèn qua `Frontlight`
     bất kỳ (độ sáng, độ ấm theo mức của powerd, tự tắt Auto Bright khi kéo tay) và tự gửi lệnh cho
     trình phát; phần phụ thuộc chủ nhà trả về dạng `PanelAction`: `Wifi`, `Bluetooth`
     (`switch_bluetooth`), `Dark`, `Rotate` (chỉ Home), `Light`, `Notify`, `OpenApp`, `Close`.
   - Ô: Wi‑Fi, Bluetooth, Airplane | Dark Mode, (Rotate ở Home), Auto Bright; hai thanh trượt đèn;
     thanh **Now Playing** khi có gì đang phát: tên sách, Playing/Paused · vị trí / độ dài chương,
     nút −15 s, play/pause, hẹn giờ ngủ (mỗi chạm: 15 → 30 → 45 phút → hết chương → tắt).
   - Trong các app: `app::dispatch` gọi `quick_panel::open_in` trước khi chuyển sự kiện cho app, đẩy
     `QuickPanelView` làm con của view gốc (như Notification): app **không phải sửa gì**, kể cả
     Audiobooks (vòng lặp riêng nhưng dùng `dispatch`). Đèn: `Context::use_device_frontlight()` đổi
     sang `KindleFrontlight` lần đầu mở bảng trên Kindle (`Context::kindle`, đặt bởi `run_kindle`).
     Wi‑Fi: `lipc-set-prop com.lab126.cmd wirelessEnable` (như `scripts/wifi-enable.sh`). Mọi thay đổi
     ghi vào `titos.toml` của Titos (`widgets::set_titos_settings`: `connections.wifi`,
     `appearance.dark-mode`, `light.on`, `light.intensity`/`warmth`, lưu đèn khi đóng bảng) vì Titos đọc lại khi khởi động; đóng bảng sau khi đổi
     gửi `Event::TitosSettings` cho app nào giữ bản sao của tệp đó.
   - **Dark mode** chung: `appearance.dark-mode` trong `titos.toml` của Titos. `app::build_context` đặt
     `fb.set_inverted` theo nó cho mọi app; Home dùng `ToggleInverted` như cũ. Emulator của các app
     giờ vẽ đảo màu (cửa sổ và ảnh chụp).
   - Home: `view/home/widgets.rs` `QuickPanel` chỉ còn là vỏ View quanh component chung (Wi‑Fi, dark
     mode, rotation qua sự kiện của Titos; tên sách ở Now Playing mở app trình phát).
   - Kênh điều khiển trình phát: `/tmp/now_playing` thêm các dòng `key=value` sau 4 dòng cũ
     (`state=playing|paused`, `position=`, `duration=`, `sleep=<phút>:<giây còn>` hoặc
     `sleep=chapter`); lệnh qua FIFO `/tmp/now_playing.ctl`, mỗi dòng một lệnh: `toggle`, `play`,
     `pause`, `back N`, `forward N`, `sleep N|chapter|off`, `open <path>`.
     `widgets::now_playing_command` (không bao giờ chặn: không ai nghe thì trả `false`),
     `widgets::listen_now_playing_commands` (luồng ngủ trong `read`, không polling).
     `$TITOS_NOW_PLAYING` đổi đường dẫn (test emulator).

## 4. Còn chưa làm

- `deploy/app-deploy.sh` chưa chạy thật trên máy (chưa deploy): lần deploy đầu của mỗi app nên
  để ý; Calculator, Sudoku, Flashcards, File Manager, Wi‑Fi Transfer, Audiobooks lần đầu đi qua
  `kindle-install.sh`. Link `scripts` cũ trong `/var/local/{calculator,sudoku,wifi-transfer}` vẫn
  còn trên máy (vô hại, xoá tay được).
- `run-emulator.sh` và `contrib/titos-app.sh` (4 app) vẫn chép mỗi app một bản, gần như giống nhau.
- Hàng riêng của Settings (thanh trượt, mạng Wi‑Fi, ảnh ngủ, bộ nhớ) và hàng sách/chương của
  Audiobooks chưa dùng `ListRow`; Notes, Flashcards chưa có danh sách kiểu này để chuyển.
- Ô tìm của File Manager và Notes vẫn riêng (mục 4); Home/Feeds của Titos vẫn vẽ header riêng.
- `app.toml` (mục launcher trong PLAN.md) và `contrib/app.conf` là hai tệp cấu hình mỗi app: gộp
  được khi launcher trong PLAN.md được làm.

## 5. Hand-off: app này mở app kia

`crates/ui/src/handoff.rs` (dùng chung cho Titos và mọi app): app thoát và ghi
`/tmp/titos_handoff.json`, `system/titos.sh` chạy app kế tiếp rồi mới tới Titos.

- Dạng: `{"app": "notes", "args": ["--open", "/mnt/us/a.md"]}` (chạy `apps/<app>.sh` với
  `args`) hoặc `{"app": "titos", "open_path": "/mnt/us/documents/b.epub"}` (Titos mở sách ở Reader
  khi khởi động, `apps/home/src/open_path.rs`). Tên app `[a-z0-9_-]+`, không ký tự điều khiển.
- Quy ước: binary của mỗi app nhận `--open <path>` (Flashcards: `--import <path>`);
  `ui::handoff::open_arg()` / `arg_value()` đọc chúng.
- Ghi: `Handoff::open_with("notes", path).write()?` rồi `Event::Quit`. `write()` chỉ chạy khi
  launcher đặt `TITOS_HANDOFF` (Titos đã cài: `handoff::available()`); không có thì app tự mở hoặc
  báo không mở được.
- `titos.sh` đọc file bằng awk (không có jq), sau mỗi lần Titos hoặc app thoát, nối tiếp tối đa 5
  app liền; hand-off cho Titos được để lại cho Titos tự lấy (`handoff::take()`). App mở ngoài Titos
  mà hand-off thì launcher chạy `titos.sh` khi app thoát. `/tmp/titos_app` cũ vẫn chạy.
- Test vòng lặp của `titos.sh` trên host: `mise run titos:test-sh` (`tools/test-titos-sh.sh`).
