# Tổ chức lại: một repo, một workspace, engine Plato tách riêng

Kế hoạch gộp `kindle-oasis-custom` và `titos/` (repo lồng bên trong) thành một repo mới, dùng lại
mã cũ. Viết 2026-12-06, sửa theo 2 đợt góp ý cùng ngày.

**Tên**: vẫn là **Titos** cho tới khi chọn được tên khác. Binary `titos`, `/var/local/titos`, task
`titos:*`, các ảnh đã sinh có chữ Titos (progress, wallpaper, màn hình USB) giữ nguyên. Repo mới ở
`~/Projects/titos`. Crate và thư mục đặt tên chung chung (`graphics`, `document`, `platform`,
`ui`), không có tiền tố, nên đổi tên OS sau này chỉ đụng tới repo, binary và đường dẫn trên máy.

## 1. Hiện trạng (đo 2026-12-06)

- 2 repo git: ngoài 51 commit; `titos/` 81 commit (50 của Plato: Bastien Dejean, Morgan
  Creekmore, randomnoise; 31 của mình), remote `upstream` là Plato, đứng yên từ 2023.
- 10 Cargo workspace rời: `titos/` (core, titos, emulator), 8 app, `tools/tap`. Mỗi cái một
  `target/`, tổng ≈ 70 GB (titos 16 GB, mỗi app 4,8–8,4 GB).
- 8 `build.rs` giống hệt nhau trong 8 app, chỉ để thêm `../titos/libs` vào đường link.
- Không track trong git nhưng cần cho build: `titos/libs/` (zlib, bzip2, libpng, FreeType, HarfBuzz
  armhf, lấy từ `plato-0.9.45.zip` bằng `titos/download.sh`), `titos/hyphenation-patterns/`.
- Rust ≈ 43k dòng trong `titos/crates`, **~59% còn là code Plato** (ước lượng bằng `git blame`
  theo tên tác giả; số chính xác đo lại ở 2.8):

  | Phần | Dòng | % Plato | Đi về đâu |
  |---|---|---|---|
  | `document/` (EPUB, HTML/CSS, dàn trang, gạch nối) | 6,6k | 91–99% | `crates/document` (trừ `prepared.rs`, `*_as_html`) |
  | `metadata.rs` | 0,8k | 97% | phần dàn trang → `document`, còn lại → `apps/home` |
  | `font/` (FreeType/HarfBuzz) | 2,2k | 89% | `crates/graphics` |
  | `geom`, `color`, `unit` | 1,5k | 99–100% | `crates/graphics` |
  | `framebuffer/` | 1,5k | 77% | `graphics` (trait, vẽ) + `platform` (Kindle) |
  | `gesture`, `input`, `device`, pin/đèn/cảm biến | 1,3k | 15–100% | `crates/platform` |
  | `view/reader` | 6,4k | 76% | `apps/home/src/reader` |
  | Widget cũ của Plato (`keyboard`, `menu`, `dialog`, `input_field`, `button`, `slider`, `presets_list`, `intermission`…) | ~3,6k | cao | `apps/home/src/legacy_ui` |
  | `library.rs`, `settings/` | 1,4k | 93–97% | `apps/home` |
  | `view/home`, `feeds`, `readable`, `ai`, `reading_stats`, `kindle.rs`, `telex`, app kit (`ui`, `list`, `kbd`, `overlay`) | ~12k | 0–6% | `apps/home`, `platform`, `ui` |

- **Các app không dùng gì của Plato ngoài nền**: 8 app chỉ dùng app kit (`ui`, `list`, `kbd`,
  `telex`, `overlay`, `app`), `View`, khoảng 30/66 biến thể của `Event`, và `Context` (fb, fonts,
  display, đèn, pin). Không app nào dùng widget cũ hay `Context.{keyboard_layouts, input_history,
  kb_rect, rng}`. Nhưng `Context` chứa `Library`, `Settings`, `PreparedSlot` của trình đọc, và
  `view/mod.rs` (`Event`, `EntryId`) import `document`, `settings`, `metadata`: vì thế Calculator
  cũng kéo theo engine EPUB, zip, zstd, gạch nối, globset, walkdir.
- Profile release khác nhau: Titos `panic = unwind` (luồng nền không được kéo cả app chết), 8 app
  `panic = abort`.

## 2. Đích đến

```
~/Projects/titos/
├── Cargo.toml                  workspace duy nhất (14 member), [workspace.dependencies], profile
├── Cargo.lock                  một bản
├── .cargo/config.toml          armhf, zigbuild
├── mise.toml
├── LICENSE-AGPLv3, NOTICE.md   giữ từ Plato
├── crates/
│   ├── graphics/   geom, color, unit, Framebuffer (trait, Pixmap, hàm vẽ), font, giải mã ảnh.
│   │               build.rs DUY NHẤT thêm libs/ vào đường link (Cargo truyền cho mọi binary dùng nó)
│   ├── document/   ENGINE TỪ PLATO: epub, html/css, dàn trang, gạch nối. Chỉ dùng graphics
│   ├── platform/   phần cứng Kindle + emulator: fb Kindle, evdev, gesture, device, pin, đèn, cảm
│   │               biến, lipc/powerd/volumd/wifi/bt, trạng thái (pin, Wi-Fi, SSH), ghi file atomic
│   └── ui/         ui::Context gọn, View + Event gọn của các app, chạy app (Kindle + emulator),
│                   status bar, header, ListRow, bàn phím, Telex, menu/dialog/ô nhập. ~0% Plato
├── apps/
│   ├── home/       binary `titos`: Home, Library, Feeds, Reader, QuickPanel, Explain, thống kê;
│   │               src/legacy_ui/ = widget, View/Event cũ của Plato
│   ├── notes/  settings/  calculator/  sudoku/  flashcards/  audiobooks/  file-manager/  wifi-transfer/
├── vendor/fsrs/    (từ flashcards/vendor, bản vá cho Rust 1.92)
├── system/         chạy trên máy: titos.sh, app-launcher, custom-mode, usb-ssh, essid, ip, wifi-*,
│                   kaf-holder, emergency, progress, kpm-app, applications/, apps/ (launcher Titos)
├── deploy/         app-dist, app-deploy, kindle-install, kindle-dedupe, kindle-connect
├── assets/         fonts, icons, keyboard-layouts, css, ảnh progress/USB, wallpapers
├── libs/           (không track) 5 thư viện armhf + download.sh (track)
├── hyphenation-patterns/   (không track, tải bằng download.sh)
├── tools/          tap (member workspace), *.py sinh ảnh, plato-share.sh
└── docs/
```

Phụ thuộc (mũi tên = "dùng"):

```
apps/home ──► ui ──► platform ──► graphics
    │                              ▲
    └──────► document ─────────────┘     document không biết gì về Kindle hay UI
apps/<khác> ──► ui   (file-manager thêm document cho ảnh bìa EPUB, bỏ được về sau)
```

### 2.1. Engine Plato tách riêng để sau viết lại

Engine là **một crate** (`crates/document`, ~7k dòng), không phải một file. Cô lập phần khó nhất
sau ranh giới crate, phần còn lại thay dần mà máy vẫn chạy. Muốn viết lại thì viết crate mới sau
cùng ranh giới rồi thay vào.

**Cắt 4 sợi dây** để `document` chỉ còn dùng `graphics` (font nằm trong `graphics`):

1. `prepared.rs` (dùng `Settings`, `ReaderInfo`, `CURRENT_DEVICE`, `font_search_path`): trạng thái
   của Reader, chuyển lên `apps/home`.
2. `toc_as_html`, `annotations_as_html`, `sys_info_as_html` (`document/mod.rs:236–338`): HTML của
   app, chuyển lên `apps/home`.
3. Hằng `settings::*` và `metadata::TextAlign` trong `engine.rs`: gom thành `LayoutConfig` (font,
   cỡ chữ, lề, giãn dòng, căn lề, `hyphen_penalty`, `stretch_tolerance`, bỏ CSS của sách) thuộc
   `document`, truyền qua API.
4. `CURRENT_DEVICE`: dpi truyền qua tham số.

**API hẹp của mình, không giữ `trait Document` của Plato.** Trait đó lộ chi tiết `HtmlEngine`
(`TextLocation::Dynamic(usize)` là byte offset trong DOM, `Location::Uri`, `BoundedText`,
`layout()` theo cách chia trang của Plato, ~20 setter). API mới theo nhu cầu Reader: `open`,
`apply_layout(LayoutConfig)`, `render_page(pos) -> Pixmap`, `page_words(pos)` (chọn chữ,
highlight, Explain), `links`, `toc()`, `search()`, `progress()`, vị trí lưu được (ổn định qua đổi
cỡ chữ), metadata. Engine Plato được bọc sau nó. Hai bước: tách crate với trait cũ (2.2), rồi
API hẹp và chuyển Reader dần (2.9).

**Giấy phép**: còn mảnh nào của Plato thì vẫn là dẫn xuất AGPL-3.0 (dùng cá nhân không sao). Muốn
thoát hẳn thì engine mới dựng từ thư viện độc lập hoặc spec EPUB/CSS, không viết sát theo
`HtmlEngine`. Năm `.so` trong `libs/` theo giấy phép riêng của chúng, không phải AGPL. Hướng đã chọn:
Rust thuần `rbook` + `blitz` + cắt trang kiểu `fulgur` (mục "Engine mới" ở phần Về sau).

### 2.2. `ui` không chứa gì của Plato; `Context` tách bằng `Deref`

- Widget cũ của Plato, `View`/`Event`/`EntryId` cũ (66 biến thể, dính `document`/`settings`/
  `metadata`) chuyển sang `apps/home/src/legacy_ui/`. `crates/ui` không kéo `globset`, `walkdir`,
  `rand_xoshiro`.
- `crates/ui` có `ui::Context` gọn (`fb`, `display`, `fonts`, `frontlight`, `battery`,
  `lightsensor`, `plugged`, `online`), `View` + `Event` gọn (đúng ~30 biến thể 8 app dùng, không
  kiểu nào của Plato) và bộ chạy app.
- `apps/home` giữ `HomeContext { pub ui: ui::Context, pub settings, pub library, pub prepared,
  keyboard_layouts, input_history, kb_rect, rng, … }` với `impl Deref<Target = ui::Context> +
  DerefMut`: hàng nghìn chỗ `context.fb`, `context.fonts` trong Home và Reader không phải sửa, và
  các hàm của `ui` nhận `&mut ui::Context` dùng được trong Home. Home giữ vòng lặp chính của nó.

### 2.3. Repo mới, giữ lịch sử để `git blame` đúng

Lịch sử là thứ duy nhất cho biết dòng nào là của Plato.

- **Gộp kiểu subtree, có sẵn trong git** (không cần `git filter-repo`, máy chưa có): clone
  `kindle-oasis-custom` thành `~/Projects/titos`, `git fetch` repo `titos/`, rồi
  `git merge -s ours --no-commit --allow-unrelated-histories` + `git read-tree --prefix=titos/ -u`.
  Toàn bộ 81 commit được giữ. **Không bao giờ `--squash`.**
- **Mỗi lần đổi chỗ là một commit chỉ có `git mv`**, không sửa nội dung; commit sau mới sửa `use`,
  đường dẫn. Vừa chuyển vừa sửa thì git không nhận ra đổi tên và blame gán cả file cho mình. Áp
  dụng cho pha 1 và mọi bước tách crate.
- **`tools/plato-share.sh`**: `git blame -w -M -C -C`; dòng "của Plato" = commit là tổ tiên của
  `upstream/master` (`git merge-base --is-ancestor`), không đếm theo tên tác giả.
- Hai repo cũ giữ nguyên, chỉ đọc, cho tới khi repo mới deploy được.

### 2.4. Build

- `[profile.release]`: `lto`, `codegen-units = 1`, `opt-level = 3`, unwind (cho `home`).
  `[profile.app]` kế thừa + `panic = "abort"` cho 8 app. Binary của profile `app` ra
  `target/arm-unknown-linux-gnueabihf/app/<id>`, không phải `…/release/`: `deploy/app-dist.sh`
  sửa theo. Chưa đổi `opt-level`: đo tốc độ dàn trang trên máy trước.
- Tên package ngắn như tên thư mục. Nếu sau này trùng tên crate ngoài thì đổi bằng khoá `package =`
  khi khai dependency, không cần tiền tố.

## 3. Các pha và task

Mỗi task một (vài) commit, mỗi pha xong là build, test, deploy được. Pha 1 chỉ đổi chỗ.

### Pha 0: Chốt repo cũ (xong 2026-12-06, xem nhật ký mục 4)

- [x] **0.1** `git status` sạch ở cả hai repo. Repo ngoài: xong (commit `9c200fb`, lint xanh).
  `titos/`: còn Home (thẻ Activity hẹp, bỏ `mark_charging`) và `scripts/usb-ssh.sh`
  (`hold_awake`) của session khác: commit hoặc bỏ (người dùng quyết).
- [x] **0.2** Đóng băng: không ai sửa repo cũ trong lúc làm pha 1–2.
- [x] **0.3** Chạy `plato-share.sh` (bản nháp) trên repo cũ, ghi số gốc vào mục 1.

### Pha 1: Repo mới, chuyển nguyên trạng (xong 2026-12-06)

- [x] **1.1** Tạo `~/Projects/titos`, gộp lịch sử (2.3). Kiểm tra `git blame -C` trên vài file
  (`document/html/engine.rs` vẫn ra Plato).
- [x] **1.2** Commit chỉ `git mv`: `titos/crates/core` → `crates/core` (tạm, tách ở pha 2),
  `titos/crates/titos` → `apps/home`, `titos/crates/emulator` → `crates/emulator` (tạm),
  `<app>/` → `apps/<app>/`, `flashcards/vendor/fsrs` → `vendor/fsrs`, `tools/tap` giữ chỗ,
  script → `system/` / `deploy/`, font/icon/css/keyboard-layouts/ảnh → `assets/`, `titos/doc` +
  `docs` + `PLAN.md` → `docs/`, `titos/download.sh` → `libs/`. Bỏ `titos/thirdparty/` (chỉ còn
  `download.sh` của MuPDF), `artworks/` không dùng.
- [x] **1.3** Workspace gốc: 12 member (core, emulator, home, 8 app, tap; sau pha 2 là 14), `[workspace.dependencies]`,
  một `Cargo.lock`, `.cargo/config.toml`, 2 profile (2.4). Sửa path dependency (`titos-core`,
  `fsrs`). Xoá 8 `build.rs` của app; `crates/core/build.rs` thêm `libs/` vào đường link.
- [x] **1.4** Sửa đường dẫn: `mise.toml` (tên task giữ nguyên), `deploy/app-dist.sh` (`assets/`,
  `libs/`, `target/` chung, `--profile app`, thư mục `…/app/`), `build.sh`/`dist.sh` của Titos,
  8 `run-emulator.sh`, `.gitignore` (`libs/*.so*`, `hyphenation-patterns/`, `target/`), lint.
  Chép `libs/` và `hyphenation-patterns/` từ `titos/` cũ (không tải lại).
- [x] **1.5** Kiểm chứng: `cargo test --workspace`; `mise run lint`; dist cả 9 và so danh sách +
  kích thước file trong `dist/` với bản cũ; emulator Titos và 1 app chạy headless; deploy Titos +
  Notes lên máy, mở thử.
- [x] **1.6** Chuyển giao: README ở 2 repo cũ trỏ sang repo mới; chép memory của Claude sang dự án
  mới; xoá `target/` cũ (≈70 GB) sau khi 1.5 xanh.
- [x] **1.7** Vá nóng (máy vẫn dùng hằng ngày, và để pha 3 deploy an toàn):
  - `kindle-install.sh`: `set +e` trong `rollback()`, timeout cho vòng `pidof`.
  - Mất dữ liệu: `close_views()` trước Reboot/LaunchApp/Quit (`app.rs:800`), đọc
    `frontlight.levels()` trước `save_toml` khi sleep (`app.rs:420`), schedule Flashcards hỏng,
    Settings ghi trắng `Settings.toml`.
  - Crash: `input.rs` EINTR + bỏ `unwrap()`, chặn `Button` khi đang ngủ, Audiobooks panic khi máy
    mới bật < 60 s, `Reader::resize` khi chỉ còn Menu (`reader/mod.rs:4255`).
  - Wi-Fi Transfer: PIN/kiểm tra Origin (khi bật trên Wi-Fi chung).

### Pha 2: Tách `core` thành 4 crate

Từ dưới lên; mỗi bước một commit `git mv` rồi một commit sửa.

- [x] **2.1** `graphics`: geom, color, unit, trait `Framebuffer` + `Pixmap` + hàm vẽ, font, giải
  mã ảnh (`document::image` về đây: Settings, Audiobooks, File Manager đang dùng). `build.rs`
  chuyển từ `core` sang. Cắt `device` (dpi qua tham số).
- [x] **2.2** `document`: `document/` trừ `prepared.rs`, phần dàn trang của `metadata`
  (`TextAlign`, `TocEntry`…), gạch nối. Cắt 4 sợi dây (2.1). Trait `Document` cũ giữ nguyên.
  Xong khi `cargo tree -p document` chỉ còn `graphics` trong các crate của mình.
- [x] **2.3** `platform`: `kindle.rs`, fb Kindle, input, gesture, device, battery, frontlight,
  lightsensor, đọc trạng thái, backend emulator (gộp `crates/emulator` và `emulator.rs`).
- [x] **2.4** Widget cũ, `View`/`Event`/`EntryId` cũ, `Context` cũ → `apps/home/src/legacy_ui/`
  (theo `core` tới khi 2.6 chuyển hẳn); `HomeContext` + `Deref` (2.2).
- [x] **2.5** `ui`: `ui::Context` gọn, `View` + `Event` gọn, bộ chạy app (`run_kindle`,
  `run_emulator`), `ui.rs`, `list`, `kbd`, `telex`, `overlay`. 8 app chuyển sang (đổi
  `use titos_core::…`, sửa các `match Event::…`). Bỏ thư viện giả `/tmp/<app>-library`.
- [x] **2.6** `home` nhận phần còn lại: `view/home`, `view/reader`, `library`, `settings`,
  `prepared.rs`, `*_as_html`, `feeds`, `readable`, `ai`, `reading_stats`, `explain`. Xoá `core`.
- [x] **2.7** Kiểm tra: `cargo tree -p calculator` không có zip, zstd, kl-hyphenate, globset,
  walkdir; ghi kích thước 9 binary trước/sau; test, lint, emulator, deploy như 1.5.
- [x] **2.8** `tools/plato-share.sh` bản chính (2.3) + cập nhật bảng mục 1.
- [x] **2.9** API hẹp cho engine (2.1): trait mới trong `document`, lớp bọc engine Plato; chuyển
  Reader theo nhóm (render trang → vị trí/tiến độ → chữ cho chọn/highlight/Explain → link, mục
  lục, tìm kiếm). Xong khi `apps/home` không dùng `Location`, `TextLocation`, `BoundedText`,
  trait `Document` cũ. Khác plan: không bọc Plato mà viết luôn engine mới (rbook + Blitz) sau
  `document::book::Book`, rồi xoá Plato; bốn nhóm của Reader vào chung một commit (engine đổi
  nên tách nhóm thì phải viết lớp chuyển đổi rồi bỏ ngay).

### Pha 3: Cấu hình và runtime trên máy

Tên vẫn là Titos, nên mọi thứ nằm trong `/var/local/titos` (không phải đổi `emergency.sh`, đường dẫn
log của `usb-ssh.sh`, `TITOS_SETTINGS`).

- [ ] **3.1** Một manifest mỗi app (`apps/<app>/app.toml`) thay `app.conf` + `contrib/app.toml` +
  `titos-app.sh` + `system/apps/*.sh`. Home và Settings đọc thư mục app để dựng Applications/Tools
  và Clear Cache, bỏ hardcode ở 4 nơi; `app-deploy.sh` đọc nó.
  Chưa làm (2026-12-10): chưa có `apps/*/app.toml`.
- [x] **3.2** `titos.sh`: Titos crash thì ghi log, chạy lại Titos (không về UI Amazon, không tắt
  Audiobooks); 3 lần trong 60 s mới về UI Amazon. Gom các cờ `/tmp/titos_*` vào một file. Sửa race
  của `browser.sh`.
  Xong phần chạy lại (2026-12-06): `CRASH_MAX=3` trong `CRASH_WINDOW=60` s rồi màn hình cứu hộ
  `titos-rescue` (không về thẳng UI Amazon). `browser.sh` không còn (Primitive Browser đã bỏ).
- [ ] **3.3** App vào `/var/local/titos/apps/<app>/` (binary, `app.toml`, dữ liệu), dùng chung
  `libs/`, `fonts/`, `icons/` của Titos (tìm font/icon theo đường dẫn chung, không theo cwd); bỏ
  `kindle:dedupe`. Migrate trên máy **bằng `mv`** (cùng ext3, không tốn thêm chỗ; `cp` rồi `rm` sẽ
  nhân đôi các file đã hard-link trên phân vùng 232 MB), từng app một, có đường lui. Checklist
  đường dẫn cũ `/var/local/<app>`: `/mnt/us/Applications/*/*.sh`, bản ghi trong `kpm.db`, launcher
  trong `/var/local/titos/apps/`, task `mise`, `app-launcher.sh`, `config.sh` của từng app.
  Chưa làm (2026-12-10): app vẫn ở `/var/local/<app>`, `kindle:dedupe` vẫn chạy sau mỗi deploy.
- [x] **3.4** Tách cấu hình hệ thống (giờ 12/24, đèn, xoay, layout Home) khỏi cấu hình trình đọc;
  ghi atomic, giữ key lạ.
  Xong 2026-12-10: `titos.toml` (`crates/ui/src/titos_file.rs`), nhóm như app Settings, chuyển một lần
  từ `Settings.toml` (giữ lại `Settings.toml.old`), xem `docs/titos/KINDLE.md`.

### Pha 4: Sửa lỗi còn lại (bản rà soát 2026-12-06)

Đối chiếu với code 2026-12-10: ✅ đã xong, ❌ còn mở, ? chưa kiểm.

- [ ] **4.1 Mất dữ liệu**: `Library::flush()` khi đóng sách/thêm highlight; Feeds/bài báo kẹt cờ
  khi xong lúc đang ở Reader (chuyển `Event::Home` tới Home trong history); `open_editor` + `cp -an`
  của Notes.
  - ✅ (2026-12-10) Đóng sách thì `flush()` ngay (`Reader::quit`); thêm, sửa, xoá bookmark,
    highlight hay ghi chú thì lưu ngay sau sự kiện đó (`Reader::save_marks`, cùng trang đang đọc).
    Thử trên emulator: highlight một từ rồi `kill -9` emulator, highlight vẫn có trong
    `.reading-states/`. `flush()` giữ lại mục ghi lỗi cho lần sau.
  - ? Feeds kẹt cờ, `open_editor` + `cp -an` của Notes.
- [ ] **4.2 Crash/UB**: `FBIOPUT_VSCREENINFO` dùng `ioctl_readwrite_bad!` với `&mut`; clip các hàm
  vẽ theo biên màn hình; `draw_alpha_mask` kiểm tra độ dài; token mxcfb tránh 0; `munmap` đúng độ
  dài; `sync_reader_info` `metadata().unwrap()` lúc `/mnt/us` bị gỡ; Feeds cắt chuỗi UTF-8.
  - ✅ `FBIOPUT_VSCREENINFO` = `ioctl_write_ptr_bad!`; token mxcfb bắt đầu từ 1; `munmap` theo `map_len`.
  - ✅ (2026-12-10) `Library::store_reader_info` (gọi từ `sync_reader_info`): sách không còn đó
    (`/mnt/us` bị gỡ) thì ghi log và bỏ qua, không panic.
  - ? Clip hàm vẽ, `draw_alpha_mask`, Feeds cắt UTF-8.
- [ ] **4.3 Bộ nhớ/treo** (512 MB): giới hạn `EpubDocument.cache`, `Reader.text`, cache bìa; giới
  hạn kích thước giải mã ảnh; dùng chung FreeType giữa các document; `PreparedSlot` không chặn UI;
  bỏ `usb-ssh.sh`/`essid.sh`/`lipc-get-prop` khỏi `render()`; dọn `*-cover.png`.
  - ✅ `EpubDocument.cache`: engine Plato đã bỏ (2.9), engine mới giữ 3 chương. Giải mã ảnh có
    ngân sách bộ nhớ (phóng ảnh). `PreparedSlot` không còn `recv()` chặn. Thanh trạng thái hỏi
    `usb-ssh.sh` trên thread và giữ kết quả (`widgets::ssh_modes`). `*-cover.png` được dọn cùng
    `<fp>.json` (`library.rs`).
  - ? Giới hạn `Reader.text`, cache bìa, dùng chung FreeType.
- [ ] **4.4 Bảo mật/thiết bị**: Wi-Fi Transfer (timeout, thread pool, lọc tên FAT32, trap
  iptables); Settings (`--` cho `lipc-set-prop`, `env_remove("TZ")`, `df -kP`); File Manager
  (không đọc file trong render, đổi tên khác hoa/thường trên FAT32, chờ paste khi thoát); Notes
  (không spawn thread mỗi phím, checkbox, CRLF).
  - ✅ Wi-Fi Transfer (1.7: timeout, tối đa 8 kết nối, tên FAT32, chặn cross-site, PIN) và
    Settings (`--`, không TZ thừa kế, `df -kP`), qua cherry-pick ngày 2026-12-06.
  - ? File Manager và Notes.

Mỗi lỗi kèm test hồi quy khi viết được.

### Về sau: thay dần phần Plato

1. Cô lập engine (2.2, 2.9).
2. Xoá `legacy_ui` (~3,6k dòng): Home và Reader dùng `kbd`, `overlay`, `list` của `ui`.
3. `gesture`, `geom` → `library`, `metadata` → `view/reader` (viết lại trên API hẹp) → `font`.
4. File Manager đọc ảnh bìa EPUB thẳng từ zip/OPF (~30 dòng), bỏ phụ thuộc `document`.
5. Cuối cùng viết lại `crates/document` (engine mới, bên dưới).

#### Engine mới: Rust thuần, không Plato, không C, không AGPL

Viết sau cùng ranh giới API hẹp của 2.9, thay engine Plato mà Reader không phải sửa.

**Các mảnh**:
- Container EPUB 2/3, mục lục, metadata, tài nguyên: `rbook` (Apache-2.0) hoặc `ebook-rs`.
- HTML/CSS, dàn trang, shaping chữ: `blitz` (`html5ever` + `stylo` + `taffy` + `parley`), vẽ bằng
  `anyrender_vello_cpu`.
- Cắt trang (`break-inside`, `orphans`, `widows`, phân mảnh hộp): tham khảo `fulgur` (MIT/Apache-2.0,
  dàn HTML/CSS theo trang, xây trên Blitz).

**Vì sao hợp với dự án này**:
- Đã chạy trên Kindle: `primitive-browser/` dùng đúng `blitz-dom` + `parley` + `anyrender_vello_cpu`
  (engine sách không cần `rquickjs`, `ureq` nên nhẹ hơn trình duyệt).
- 100% Rust: bỏ được 5 `.so` C (FreeType, HarfBuzz) trong `libs/` khi chuyển sang `parley` +
  `harfrust` + `vello_cpu`.
- Giấy phép sạch (MIT/Apache-2.0; `stylo` MPL-2.0): không lây copyleft sang các app.
- Một engine cho cả EPUB 3 lẫn bài Feeds: bỏ được bộ lọc HTML thủ công của Feeds.

**Đánh đổi**:
- Không cắm là chạy: tự viết tầng nối EPUB → DOM Blitz → cắt trang theo viewport → toạ độ chữ cho
  chọn chữ, highlight, Explain (`page_words`).
- `blitz` còn `0.3.0-beta`, API đổi giữa các bản: ghim phiên bản như `primitive-browser`.
- RAM và CPU: `stylo` + `taffy` dựng cây style thật, nặng hơn Plato khi dàn trang lần đầu. Chỉ nạp
  từng chương (spine item) vào Blitz, không gộp cả sách vào một DOM; LRU 2–3 chương; dàn trang kế
  tiếp ở nền (như `prepared.rs` bây giờ). **Phải đo trên máy** (512 MB RAM, ARMv7 1 GHz) với một
  chương dài 100–200 KB HTML trước khi quyết.

**Hai điểm Plato đang mạnh, không được tụt**:
1. Căn đều hai bên: Plato dùng Knuth-Plass (tối ưu khoảng trắng cả đoạn) + gạch nối, sách tiếng
   Anh trông như sách in. `parley` ngắt dòng tham lam từng dòng và không gạch nối. Tiếng Việt gần
   như không thấy khác; tiếng Anh thì chèn soft hyphen (`\u{00AD}`) bằng crate `hyphenation`
   (MIT/Apache-2.0) trước khi đưa vào `parley`, được ~90–95% độ đẹp của Plato.
2. Tốc độ mở chương và RAM (xem đánh đổi ở trên).

**Ràng buộc cho API hẹp (2.9)** để engine này cắm vào được: vị trí là một số (chương + offset trong
chương gói được vào đó), ổn định qua đổi cỡ chữ; `LayoutConfig` (font, cỡ chữ, lề, giãn dòng, căn
lề, bỏ CSS của sách) ánh xạ được sang CSS; `hyphen_penalty`/`stretch_tolerance` là của Knuth-Plass,
engine khác được bỏ qua.

**Spike (2026-12-06, `spikes/blitz-epub/`)**: rbook mở sách, Blitz dàn một chương, cắt trang theo
dòng, vello_cpu vẽ; cùng chương qua engine Plato (`--plato`), mỗi engine một process để đo đỉnh RSS.
Chương 254 KB HTML của `tien.epub` (32 k từ, 2 ảnh PNG ~1,7 MB), màn 1264×1680, 11 pt, trên Kindle
(Titos đang chạy bên cạnh):

| | Mở + dàn chương | RSS đỉnh | Vẽ 1 trang |
|---|---|---|---|
| Plato | 1,8 s | 26 MB (13 MB sau dàn) | 85 ms (trang đầu có ảnh 306 ms) |
| Blitz, bỏ ảnh | 1,2 s (parse 0,1 + style/layout 1,1) | 31 MB (21 MB sau dàn) | 105–125 ms |
| Blitz, có ảnh | 7,2 s (giải mã ảnh 6 s lúc parse) | 150 MB | 200 ms (trang đầu 544 ms) |

Kết luận:
- Chữ: Blitz **nhanh hơn** Plato khi dàn chương (1,2 s so với 1,8 s), tốn thêm ~8 MB, vẽ chậm hơn
  ~30 %. Đủ dùng.
- Ảnh: Blitz giải mã ảnh cỡ gốc ngay khi parse (6 s, +120 MB). Engine mới phải tự nạp ảnh: thu nhỏ
  về cỡ trang trước khi đưa cho Blitz, và chỉ nạp ảnh của trang sắp hiện.
- `BaseDocument` không `Send` (Stylo, `HtmlParserProvider`): không bỏ vào `Arc<Mutex<…>>` như
  `Box<dyn Document>` bây giờ. Engine mới chạy trên một luồng riêng giữ các DOM; `Book` mà Reader
  cầm là phía gửi yêu cầu (dàn nền, tìm kiếm, `prepared.rs` vẫn chạy được).
- Build cho `arm-unknown-linux-gnueabihf.2.19` (đích của Titos, glibc 2.19) được; binary spike 19,5 MB
  (cả hai engine). Phải đo lại kích thước Titos khi gắn vào (`/var/local` 232 MB).
- Còn phải làm (thấy trên ảnh): áp `LayoutConfig` (font, cỡ chữ, lề) bằng CSS đè lên CSS của sách;
  justify tham lam để lại khoảng trắng rộng (gạch nối + soft hyphen, xem trên); cắt trang khi ảnh
  hoặc khối vắt qua hai trang (`fulgur`).
- Vẽ trang: cuộn bằng `set_viewport_scroll`, không dùng `y_offset` của `paint_scene` (chỉ dời chỗ
  vẽ, trang sau ra trắng).

Chạy lại: `cargo build --release --features plato` trong `spikes/blitz-epub` (dùng `Cargo.lock` của
`primitive-browser`: rustc 1.92 chưa đủ cho `parlance` mới), `cargo-zigbuild … --target
arm-unknown-linux-gnueabihf.2.19` cho máy; trên máy chạy Blitz trong thư mục có `fonts/`
(`SPIKE_FONTS`), Plato trong `/var/local/titos` (engine Plato đọc `fonts/` cố định),
`LD_LIBRARY_PATH=/var/local/titos/libs`.

## 4. Chạy tự động (Claude Code làm từ đầu tới cuối)

**Làm một mình được**: pha 1, pha 2 (trừ phần thử trên máy), 1.7, phần lớn pha 4: build, test,
lint, emulator headless (SDL offscreen + `TITOS_SCRIPT`), deploy qua SSH, chạm thử bằng `tools/tap`.

**Dừng lại chờ người dùng** (ghi vào nhật ký bên dưới rồi làm task khác không phụ thuộc):
- 0.1 (thay đổi của session khác trong `titos/`): phải quyết **trước** khi chạy.
- Máy không kết nối được, hoặc deploy làm Titos không lên lại sau 1 lần thử sửa.
- 3.3 (di chuyển dữ liệu trên máy) chỉ chạy khi người dùng đã cho phép trong phạm vi lần chạy.
- Không push, không xoá repo cũ, không xoá `target/` cũ trước khi 1.5 xanh.

**Đã chốt cho lần chạy đầu (2026-12-06)**:
- 0.1: commit cả hai thay đổi dở trong `titos/` (Home, `hold_awake`) sau khi build + lint xanh.
- Phạm vi: pha 0, pha 1, 1.7, pha 2. **Không** làm pha 3 (không di chuyển dữ liệu trên máy).
- Được deploy Titos và app lên Kindle qua SSH và chạm thử bằng `tools/tap`.

**Nhật ký** (Claude cập nhật sau mỗi task, để tiếp tục được sau khi ngắt):

| Thời gian | Task | Kết quả | Commit |
|---|---|---|---|
| 2026-12-06 11:50 | 0.1 | Commit Home (Activity hẹp) và `hold_awake` trong `titos/` cũ; deploy Titos để máy không tự ngủ khi SSH qua USB | titos `479e375`, `b22a73e` |
| 2026-12-06 12:00 | 0.3 | Số gốc theo tổ tiên `upstream/master`: 61% Plato (document 91%, reader 78%, font 89%). `titos/` cũ là clone nông (gốc 63ecc33): dòng cũ hơn tính cho commit gốc, vẫn là Plato | — |
| 2026-12-06 12:10 | 1.1 | `~/Projects/titos`: clone repo ngoài + subtree merge `titos/` (fetch `--update-shallow`). Blame vẫn ra Bastien Dejean | `8af06d9` |
| 2026-12-06 12:20 | 1.2 | 632 file `git mv`, tất cả R100 | `f8251bb` |
| 2026-12-06 12:40 | 1.3–1.5 | Workspace 12 member, profile `app`, 1 `build.rs`; test xanh, lint xanh (danh sách rộng hơn, thêm 3 sửa nhỏ); 10 dist giống bản cũ từng file (trừ comment); emulator Titos + Notes chạy headless; deploy Titos + Notes lên máy, mở/thoát Notes bằng `tap` | `fb7179a` |
| 2026-12-06 12:50 | 1.6 | `MOVED.md` ở 2 repo cũ; memory chép sang dự án mới; xoá 65 GB `target/` cũ. `~/.ssh/config` (ProxyCommand) vẫn trỏ `kindle-oasis-custom/scripts/kindle-connect.sh`: còn chạy vì repo cũ còn đó, đổi tay khi muốn | — |
| 2026-12-06 13:00 | 1.7 | 4 subagent (worktree riêng), xem lại rồi `cherry-pick -x`. Home: đóng view trước khi quit/reboot/mở app, lưu độ sáng khi ngủ, luồng input sống qua EINTR/lỗi đọc, bỏ nút khi màn hình ngủ, resize Reader không panic. Flashcards: lịch hỏng để riêng `.bad-<giờ>` rồi dựng lại từ log. Audiobooks: `last_awake` là `Option`, chặn tần số 0, phát hết cuối sách (`Sink::drain`, chưa thử trên máy), join luồng player. Settings: không ghi đè khi đọc lỗi, `--` cho lipc-set-prop, bỏ `TZ` khi gọi date/hwclock, `df -kP`. `kindle-install.sh`: chờ có hạn, rollback đi hết | `e7f62b6`, `6e56494`…`c49c7a0`, `a4fbe31`…`f761bd1` |
| 2026-12-06 13:10 | 2.1 | `crates/graphics`: geom, color, unit, device, Framebuffer/Pixmap, font; fb Kindle ở lại `core` tới 2.3 | `4a29839`, `0238a42` |
| 2026-12-06 13:30 | 2.2 | `crates/document` chỉ phụ thuộc `graphics`: `config` (TextAlign + mặc định dàn trang), `helpers` (decode_entities, Normalize). Trang HTML của Titos (mục lục, ghi chú, bookmark, thông tin máy) sang `document_html.rs` | `ff96926`, `ddda0fb` |
| 2026-12-06 13:40 | 1.7 | Wi-Fi Transfer (subagent): chặn cross-site/DNS rebinding (Host + Origin), server HTTP riêng thay `tiny_http` (timeout, tối đa 8 kết nối), `.part` ngắn trong `/mnt/us/.wifi-transfer` và luôn xoá, tên hợp lệ FAT32, đóng cổng 8080 khi launcher bị dừng. Chưa có PIN | `bbcb443`…`87c8a4e` |
| 2026-12-06 13:50 | 2.3 | `crates/platform` chỉ phụ thuộc `graphics`: `ButtonScheme` về `platform::input`, `gesture_events` generic theo kiểu event của bên gọi | `47d484b`, `5049f6c` |
| 2026-12-06 14:10 | 2.4–2.5 | Giải mã ảnh về `graphics`. `crates/ui` (graphics + platform): View/Event gọn (15 biến thể), `ui::Context` gọn, notification, widgets (ui.rs cũ), kbd, list, overlay, telex, `text::fold`, bộ chạy app, backend emulator (script generic `ScriptEvent`). 8 app chuyển sang `ui`; `EntryId::Quit` → `Event::Quit`; bỏ thư viện giả. Khác plan: không có `legacy_ui/` + `HomeContext`/`Deref`: Home giữ nguyên cây view Plato và `Context` của nó (chỉ dùng hàm vẽ của `ui`), nên không phải sửa chỗ nào | `c5d880c`, `b304111`, `52b06ba`, `bda6570` |
| 2026-12-06 14:30 | 2.6 | `apps/home` = lib `home` + bin `titos`, `titos-emulator`; xoá `crates/core`, `crates/emulator`; script, task mise, comment theo | `bb42aef`, `6395b1a` |
| 2026-12-06 14:30 | 2.7 | `cargo tree -p calculator`: không còn zip, zstd, kl-hyphenate, titos-core; còn walkdir + globset (graphics nạp font). Binary armhf: titos 8.29 MB; calculator 3.35 MB (cũ 3.59), notes 3.68 (3.92), file-manager 5.56 (5.73), settings 3.68, sudoku 3.33, flashcards 3.51, audiobooks 5.33, wifi-transfer 3.42. Test 41 bộ xanh, lint xanh, 9 emulator chạy, 10 dist đủ tệp | — |
| 2026-12-06 14:35 | 2.8 | plato-share: document 97%, graphics 86%, platform 56%, home 55%, ui 17%, 8 app 0%; tổng 42% (63.9 k dòng) | — |
| 2026-12-06 14:45 | 2.9 | Bước đầu: `document::LayoutConfig` + `Document::configure` (một lệnh dàn trang); `prepared::LayoutSettings` là kiểu đó. Chưa làm: Reader vẫn dùng `Location`/`TextLocation`/`BoundedText` và các setter lẻ khi đổi từng tuỳ chọn | `b99bcc1` |
| 2026-12-06 15:15 | Kiểm tra | Deploy Titos + 8 app lên máy; chạm thử: mở Calculator (7×6 = 42), Notes (gõ bằng bàn phím), File Manager (xem ảnh PNG), Settings (Storage), nút Home quay về Titos mỗi lần; không panic trong log | — |
| 2026-12-06 14:25 | 2.9 | API hẹp `document::book` (`Book`, `Pos`, `Word`, `Link`, `Chapter`, `Target`) + engine `blitz`: rbook + Blitz trên một thread riêng mỗi sách, 3 chương giữ sẵn; ảnh tới Blitz là SVG rỗng cùng cỡ, vẽ lúc render; vị trí như Plato (byte trong nguồn) nên vị trí đọc, bookmark, highlight cũ vẫn đúng; test sách EPUB sinh ra + `tien.epub` ra PNG | `b0b8c6f` |
| 2026-12-06 14:25 | 2.9 | Reader, `prepared`, trang HTML sinh ra, `Annotation`, sự kiện (`GoToTarget`) qua `Book`; một `set_layout` thay các setter lẻ. Căn lề của Reader chỉ đè `justify`/`left` của sách (tiêu đề giữa, khối thụt lề giữ nguyên), chuỗi `<br>` thành một ngắt + khoảng nhỏ. Home (bìa, đoạn trích), intermission, thumbnail file-manager, test | `015079a`, `769bc12`, `db8b3a1` |
| 2026-12-06 14:25 | 2.9 | Xoá engine Plato khỏi `document` (`epub/`, `html/`, API cũ; −6 k dòng) và crate chỉ nó dùng (kl-hyphenate, paragraph-breaker, xi-unicode, septem, zstd…). `apps/home` không còn `Location`/`TextLocation`/`BoundedText`/`Document`. Test toàn workspace, lint, `titos:check`, emulator (mở `tien.epub`, lật trang) xanh | `0289c2f` |
| 2026-12-06 14:25 | 2.9 | Đo trên Kindle (test `render_a_book`, chương 254 KB, trước khi giữ cache glyph): trang đầu 3,1–4,7 s (dàn 1,5–2,8 s + gom chữ 1,7 s), đỉnh RSS 50 MB, vẽ ~480 ms/trang (dựng scene 240, raster 147, đổi màu 87). Sau đó: giữ một renderer mỗi sách (cache glyph của vello_cpu), đổi màu nhanh hơn: chưa đo lại vì máy mất kết nối | — |
| 2026-12-06 15:10 | 2.9 | Đo lại trên Kindle (`render_a_book`, `tien.epub`, 3 lần, Titos chạy song song): trang đầu 3,3 s, vẽ ~410 ms/trang (trang có bảng 730 ms), đỉnh RSS 50 MB. Plato cùng sách: 1,8 s, 85 ms, 26 MB. Cache glyph chỉ bớt ~15 % thời gian vẽ | — |
| 2026-12-06 15:10 | 2.9 | Gộp `wifi-transfer-pin`; deploy cả 9 app. Trên máy: bìa Calibre (`<image>` trong `<svg>`) trắng trơn → sửa (duyệt `<svg>` theo DOM, ảnh `vertical-align: top` để bìa không tràn sang trang trắng), test `svg_cover`; đọc tiếng Việt, lật trang, menu Reader, PIN Wi-Fi (403 khi chưa có PIN/sai PIN, 200 sau PIN) đều đúng; log không có panic. Còn: ô vuông thay ký tự ☑ trong một sách (thiếu glyph) | `07cfefb`, `db5f6c6` |
| 2026-12-06 16:30 | 2.9 | Tăng tốc engine (theo `partner.md`), đo trên Kindle bằng `render_a_book`, `tien.epub` (chương 254 KB), mỗi bước 3 lần. (1) Chữ của trang tìm khi trang hỏi, không gom cả chương lúc dàn (32 k từ → 834 khối): trang đầu 3,33 → 1,69 s, `page_words` 5–15 ms/trang; vị trí và chữ của 400 trang đầu giống hệt trước. (2) Vẽ thẳng vào pixmap xám (`blitz::paint`: glyph skrifa + tiny-skia, cache mask cả sách), bỏ vello_cpu: trang chữ ~410 → 25–53 ms (100–113 ms lúc cache glyph còn trống), trang có ảnh 120–450 ms (giải mã ảnh), RSS 49,4 → 42,4 MB; ảnh so với vello_cpu: lệch trung bình < 1 mức xám. (3) Regex biên dịch một lần, không chép chương khi không có gì để thay, font đọc một lần mỗi process: chương thứ hai 591–643 → 581–599 ms (trong nhiễu). (4) Không giữ byte ảnh (đọc lại khi vẽ): RSS 46,7 → 37,3 MB (bài đo giờ dàn thêm chương cuối), trang có ảnh +20–40 ms. (5) Reader vẽ trang kế/trước ở luồng phụ (`StorePixmap`), luồng chính chỉ cất vào cache: thử trên emulator, chưa đo trên máy | `a01bbd1`, `7d5af1c`, `2df7e2a`, `b510c78`, `adc30e8` |
| 2026-12-06 16:30 | 2.9 | Số hiện tại trên Kindle so với Plato (cùng sách): trang đầu 1,65–1,75 s (Plato 1,8 s); trang chữ 25–55 ms (85 ms); đỉnh RSS 35,4 MB sau chương đầu + 8 trang, 37,3 MB thêm chương cuối (26 MB). Dàn chương 1,5 s = parse XHTML ~0,4 s (+0,12 s lần đầu mỗi process; html5ever không nhanh hơn) + shaping ~0,65 s + style 0,12 + layout 0,12. Chưa làm: giữ chương theo dung lượng (với prefetch hai phía, giữ < 2 chương sẽ dàn lại liên tục ở biên chương), giải mã ảnh lớn nhanh hơn, kích thước binary Titos sau khi bỏ vello_cpu | `e15c7ae` |
| 2026-12-06 17:10 | 2.9 | Ngắt từ tiếng Anh (và mọi ngôn ngữ có pattern trong `hyphenation-patterns/`; tiếng Việt không đổi): soft hyphen chèn vào chữ trước Parley (kl-hyphenate + zstd quay lại, đọc bản `.zst` trên máy), dấu gạch vẽ tay ở cuối dòng ngắt; bỏ qua tiêu đề, code, chữ căn giữa; vị trí từ vẫn đúng byte trong nguồn. Sách “How to Do More with Less” căn đều, 60 trang: khoảng cách giữa từ trung bình 20,1 → 16,5 px, p90 32,2 → 22,2 px, rộng nhất 149 → 103 px. Kindle: chương 143 khối 111–129 → 114–130 ms (trong nhiễu), RSS +0,3 MB. `render_a_book` nhận `ALIGN=justify` | `ccde191` |
| 2026-12-06 17:10 | 2.9 | Dàn sẵn chương sau khi sách rảnh, từ 3 trang trước cuối chương (trên thread của sách, giữa hai việc: document Blitz không chuyển thread được). Kindle, `tien.epub`, đọc 3 trang cuối chương 0 mỗi trang 2 s rồi sang chương 1 (dàn ~690 ms): lật sang chương mới 1175–1189 → 449–481 ms (còn lại là vẽ trang đó), RSS như cũ. `render_a_book` nhận `TURN` | `d6feea2` |
| 2026-12-06 17:10 | 2.9 | Thử app thật trên Kindle (deploy, `tap`, chụp fb0): lật trang, nhảy chương qua mục lục, chọn chữ, tìm đều chạy. Sửa: chữ bị ngắt qua hai dòng thành “experi ence” khi chọn/tìm/giải thích và trong đoạn trích ở Home (“exam ples”): phần đầu giữ soft hyphen như Plato, Reader và Home nối lại; tìm cụm vừa chọn 1 → 6 kết quả. Ô vuông thay ▸ (U+25B8, không phải ☑) trong “AI Agent Mastery”: Kindle không có font hệ thống để fontique fallback → chữ Latin/Hy Lạp/Kirin và ký tự chung fallback sang Noto Sans, Symbols2, Symbols, Math, Emoji, Droid; vẽ đúng, tốc độ và RSS như cũ | `5a2374c`, `04a1557` |
| 2026-12-06 17:10 | 2.9 | Ảnh: JPEG cho màn xám giải mã thẳng ra luma (zune-jpeg, như thumbnail). Giải mã nhỏ hơn bằng DCT không áp dụng được: ảnh vẽ rộng bằng cột chữ (1075 px) từ ảnh 250–1600 px, không bao giờ ≤ một nửa; cache ảnh đã giải mã (4 ảnh mỗi chương, đúng cỡ vẽ) có sẵn. Kindle, `tien.epub`, 18 JPEG trong 80 trang đầu: giải mã 2222 → 1201 ms, đọc + giải mã + đổi cỡ 4077 → 2858 ms; 80 trang 9,4 → 8,0 s, trang chậm nhất 528 → 472 ms; ảnh giống hệt (lệch 0,004/255) | `4a70d71` |
| 2026-12-06 20:10 | 3.x Features | Hand-off giữa các app: `/tmp/titos_handoff.json` (`crates/ui/src/handoff.rs`, dùng chung) — `{"app", "args", "open_path"}`; `titos.sh` đọc bằng awk (không jq, kiểm tên app, chặn ký tự điều khiển), chạy `apps/<app>.sh` kèm tham số, nối tiếp tối đa 5 app rồi về Titos; hand-off cho Titos → Titos mở sách ở Reader khi khởi động. Launcher chuyển tham số cho binary (`--open`), đặt `TITOS_HANDOFF`. `/tmp/titos_app` vẫn chạy. Test host: `tools/test-titos-sh.sh` (Titos/app/lipc giả, namespace riêng) | `9d01cd7` |
| 2026-12-06 20:10 | 3.x Features | File Manager mở tệp bằng đúng app qua hand-off: `.epub/.html` → Reader của Titos, `.md` → Notes (`--open`: sửa tại chỗ, tệp chỉ đọc thì chép vào kho Notes), `.mp3/.m4b` → Audiobooks (`--open`, phần của agent B), `.tsv` → hỏi “Import into Flashcards?” rồi Flashcards `--import` (chép vào `/mnt/us/flashcards`, không đè tên, mở luôn bộ thẻ). Không có Titos: `.md`/`.tsv` vẫn xem như chữ, còn lại báo cần Titos. Thử trên emulator | `3cb95d6` |
| 2026-12-06 20:30 | 3.x Features | Safe mode trong `titos.sh`: Titos thoát khác 0 (lỗi, panic, tín hiệu) mà không có hand-off/reboot/deploy/USB → chạy lại; lần crash thứ 3 trong 60 s → màn hình cứu hộ `titos-rescue` (crate mới `apps/rescue`, đóng gói cùng Titos): Retry Titos, Open Settings (rồi quay lại), USB drive (`usb-ssh.sh drive`, chỉ khi cắm cáp), Amazon UI, xem 30 dòng cuối `info.log`; lựa chọn = exit code. Không có/lỗi `titos-rescue`, hoặc có `/mnt/us/DISABLE_LAUNCHER` → UI Amazon như cũ. `wake_powerd` trước Titos và màn hình cứu hộ. Lưu settings lỗi không còn làm Titos thoát 1. Chạy `scripts/power-watch.sh` (agent D) cạnh watcher USB, dừng khi vòng lặp hết. Test host: 16 kịch bản trong `tools/test-titos-sh.sh` | `16c84c4` |
| 2026-12-06 20:10 | 3.x Features | `system/scripts/power-watch.sh` (titos.sh chạy/dừng; một bản, pid ở `/tmp/power-watch.pid`): ghi pin mỗi lần ngủ/thức vào `battery.log`, tắt Wi‑Fi khi ngủ và sau N phút rảnh (`power.conf`), không khi có phiên SSH qua Wi‑Fi, Wi‑Fi Transfer, hay đang chọn SSH Wi‑Fi. Thử trên PC với lipc/netstat giả (16 kiểm tra), shellcheck sạch. Chưa chạy trên máy | `bcea65d` |
| 2026-12-06 20:10 | 3.x Features | Settings: Power & Sleep có "Battery drain asleep" (%/giờ 7 ngày, các lần ngủ gần nhất), "Wi‑Fi off while asleep", "Wi‑Fi off when idle"; System → Logs (500 dòng cuối info.log, usb-ssh.log, custom-mode.log, battery.log, chữ mono, mở ở trang mới nhất); System → Back up my data (`/mnt/us/titos-backup-YYYYMMDD.tar.gz`, `.part` rồi đổi tên, kiểm chỗ trống; không sách, cache, log, ai.toml). Emulator: đường dẫn máy dưới `settings-data/root` | `42bbfb8` |
| 2026-12-06 20:10 | 3.x Features | Wi‑Fi Transfer: trang web liệt kê các bản backup, tải về qua `GET /api/backup?name=` (vẫn cần PIN và Host đúng; chỉ đúng tên `titos-backup-YYYYMMDD.tar.gz` ở gốc, không thư mục, không link) | `59543e0` |
| 2026-12-06 20:20 | 3.x Features | Audiobooks điều khiển từ xa: `/tmp/now_playing` thêm `state`, `position`, `duration`, `sleep` (sau 4 dòng cũ), lệnh qua FIFO `/tmp/now_playing.ctl` (`toggle`, `back 15`, `sleep 15\|chapter\|off`, `open <path>`; client `widgets::now_playing_command`). Nền: tạm dừng từ xa thì chờ (tối đa 30 phút) thay vì thoát. Hẹn giờ ngủ 15/30/45 phút hoặc hết chương, nút trên màn Player; hết giờ: dừng, đóng gst-launch, lưu, thôi giữ máy thức. `--open <path>` (launcher chuyển tiếp, đang chạy nền thì gửi qua FIFO). Thử emulator: `--open`, lệnh từ shell, panel trong Audiobooks | `5426e30` |
| 2026-12-06 20:20 | 3.x Features | Quick Panel chung (`ui::quick_panel`): component trạng thái+vẽ+hit-test; `app::dispatch` mở nó cho cả 8 app (chạm/vuốt xuống status bar), Home bọc cùng component (thêm Rotate, tên sách mở trình phát). Wi‑Fi, Bluetooth, Airplane, Dark Mode, Auto Bright, độ sáng/ấm, thanh Now Playing (−15 s, play/pause, hẹn giờ). Dark mode chung = `inverted` của `Settings.toml` Titos, mọi app áp lúc khởi động; app ghi `wifi`/`inverted`/`[frontlight-levels]` vào đó. Emulator: Home (vuốt, chạm), Calculator, Audiobooks; Home điều khiển Audiobooks emulator thật qua FIFO | `2ce525e`, `81e7aa5` |
| 2026-12-06 20:20 | 3.x Features | Popup Explain có nút “Lưu vào Flashcards”: mặt trước = từ + câu chứa nó, mặt sau = IPA + nghĩa (prompt giờ luôn xin IPA giữa hai dấu `/`), thêm một dòng vào `/mnt/us/flashcards/Reading.tsv` đúng định dạng deck (tab/xuống dòng/`<>&"` được mã hoá), không trùng (so mặt trước), nút thành “Đã lưu”. `FLASHCARDS_DIR`, emulator ghi vào `flashcards-data/`. Thử emulator với API giả qua `api-url` | `bac542b` |
| 2026-12-06 20:20 | 3.x Features | Menu chọn chữ có “Gửi sang Notes”: thêm trích dẫn (`> …`, rồi chương · trang · ngày) vào note của sách trong `/var/local/notes/data` (tìm theo tiêu đề, không có thì tạo `# Tên sách` + tác giả); bài Feeds thì note mang tên bài, ghi nguồn + link. Tạm dùng `EntryId::New` (không chỗ nào khác dùng) vì không được sửa `view/mod.rs`. `NOTES_DIR`, emulator `notes-data/` | `f862fa4` |
| 2026-12-06 20:20 | 3.x Features | Tìm kiếm chung (chưa gắn vào Home): `search.rs` (sách, highlight, notes, bài đã lưu; bỏ dấu/hoa thường, xếp hạng, nhóm theo loại, snippet; có test) và màn `view/search.rs` (ô tìm + bàn phím chung có Telex, kết quả khi gõ, chia trang). Mở sách/highlight (đúng vị trí)/bài báo chạy được; note phát `open_note_event` chờ nối hand-off. Thử emulator bằng hook tạm (đã bỏ) | `ce8aa2a`, `08ec179` |
| 2026-12-06 20:25 | 3.x Features | Gộp 4 nhánh (A hand-off/File Manager/safe mode, B Quick Panel/Audiobooks, C Reader→Flashcards/Notes/tìm kiếm, D power-watch/Settings/backup) vào `features/round3` trên main d17cfd3. Home: ô tìm kiếm toàn cục dưới status bar (chỉ màn Home) mở màn tìm kiếm; ghi chú tìm thấy mở Notes qua hand-off `notes --open`; `EntryId::SendSelectionToNotes` thay cho `New`. Settings đọc lại Settings.toml của Titos khi Quick Panel đổi nó (`Event::TitosSettings`), không ghi đè dark mode/Wi‑Fi/đèn. Emulator: ô tìm → gõ “tien” → sách + ghi chú, mở sách, hand-off ghi chú | `5bc826a`, `9b3a294` |
| 2026-12-06 21:25 | 3.x Thử trên máy | `features/round3` (trên main 127af8f) trên Kindle, SSH USB, cáp cắm. Đạt: Quick Panel (Home, Calculator, Notes; đèn đổi /sys ngay, dark mode ghi Settings.toml), Explain → Flashcards (Reading.tsv, không trùng; mặt trước chỉ câu của mục, bỏ dấu ▸), chọn chữ → Notes, File Manager mở .epub (Reader), .md (Notes `--open`), .tsv (hỏi rồi nhập Flashcards), .mp3 (Audiobooks `--open`, phát), tìm kiếm toàn cục (sách + ghi chú, mở ghi chú qua hand-off), Audiobooks hẹn giờ “hết chương” (dừng ở đầu chương 2), Settings Power (drain, Wi‑Fi off khi ngủ/rảnh ghi power.conf), Logs, Backup (50 mục, tải qua Wi‑Fi Transfer giống hệt từng byte, 403 không cookie, 404 `../`), safe mode (3 lần crash → rescue, Show log, Settings rồi về rescue, Retry → Titos). Sau mỗi lần Titos chạy lại: powerd active, đúng 1 `usb-ssh.sh watch`, 1 power-watch. Sửa: power-watch nhận lệnh lipc-wait-event đã bị đổi `,` → ` `; ngữ cảnh lựa chọn dừng ở mục/đoạn; Settings bỏ → và − (font không có). Chưa thử trên máy: dòng battery.log khi ngủ/thức (cần nút nguồn), rescue “Amazon UI”/“USB drive” (đã có test host) | `abfe64e`, `93dca02`, `31c7828` |
| 2026-12-06 22:30 | 3.x Features | Bỏ hàng ô tìm kiếm ở Home (đẩy mất Activity ở cả hai layout, Recently Added ở Dashboard). Thanh dưới thu gọn thành viên thuốc giữa màn hình (Application · Home · Feed), nút tìm kiếm tròn viền đậm bên phải (chỉ màn Home). Màn tìm kiếm tiếng Anh: ô tròn có nút xóa, Quick search (Books/Notes/Highlights/Annotations/Articles: chưa gõ thì liệt kê loại đó, đã gõ thì lọc và hiện số), Recent searches (`search-history.txt`, 8 mục, Clear), Suggestions (bìa sách chưa đọc rồi sách dở lâu nhất), nút sliders: Best match/Most recent. Highlight có ghi chú thành Annotations như Home đếm. Thử emulator (cả hai layout, lọc, menu, Clear, lưu lịch sử khi mở) và trên máy (Classic, màn tìm kiếm) | `857c18a` |

## 5. Rủi ro

- **Session khác sửa `titos-core`** trong lúc pha 1–2 đổi chỗ gần như mọi file: thay đổi song song
  phải chuyển tay. Vì thế 0.1–0.2.
- **Một `Cargo.lock`**: các app có thể đang ở bản dependency khác nhau; gộp lại có thể đổi hành
  vi (test, thử trên máy).
- **2.4–2.5** đụng mọi `View` và `match Event` của 8 app: lớn nhất, chia theo từng app.
- **3.3**: `/var/local` chỉ 232 MB; dùng `mv`, từng app, có đường lui.
- **Máy ngủ khi đang chạy tự động** làm rớt SSH: `hold_awake` của `usb-ssh.sh` (đang chờ ở 0.1)
  giữ máy thức khi SSH qua USB.
