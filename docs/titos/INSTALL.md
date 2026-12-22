# Cài Titos ngay trên Kindle (KPM)

> Repo này chỉ phát hành và cài cho **Kindle Voyage** (2026-12-22). Installer từ chối mọi máy khác. Trên một
> Voyage chưa có Titos, installer tự tạo ảnh ext3 (`docs/kv/PORT.md` §9); mới thử trên PC, chưa thử trên máy.

Mục tiêu: người dùng đã jailbreak (có KPM, xem `docs/00-jailbreak.md`) cài Titos mà không cần PC hay
SSH. Cài xong, Titos tự mở mỗi lần khởi động máy (tắt trong Settings → This Kindle → Open at
startup); dù bật hay tắt, **Titos** luôn có trong Library để mở bằng tay. Trang hướng dẫn: **https://titoetoet.github.io/titos-voyage/**.

Gõ vào ô tìm kiếm của màn hình chính Amazon, từng dòng:

```
;kpm add-repo titoetoet.github.io/titos-voyage/kpm.json
;kpm update
;kpm install titos
```

**Vì sao không bấm Install trên trình duyệt:** đã thử trên Kindle (2026-12-15). Trình duyệt báo
"Invalid file type… Only files with extension .azw, .prc, .mobi or .txt", tức là không tải được `.sh`.
Thông tin cũ cho rằng Sanctuary tải được `.sh` là sai: Sanctuary ghi file qua một lỗ hổng chứ không
qua cơ chế tải bình thường.

**Vì sao URL không có `https://`:** ô tìm kiếm bỏ dấu `:` (KPM issue #5). KPM gọi libcurl
(`src/simpleGET.c`) với `FOLLOWLOCATION`. URL không có scheme thì libcurl tự đoán là `http://`, và
GitHub Pages chuyển hướng sang `https://`. Đây mới là suy luận từ mã nguồn, chưa thử trên máy.
Lệnh `;kpm` đi qua `kpp_app_cmds.json`, rồi `/var/local/kmc/sbin/kpm.sh`, rồi `kpm --fbink $*`
(jb.sh `system_patcher`).

## 1. Cách nó chạy

```
;kpm install titos ── kpm tải titos_1.0.N_kindlepw2.kpkg (đường dẫn tương đối so với kpm.json)
  giải nén vào /mnt/us/kmc/kpm/packages/titos/, chạy install.sh trong thư mục đó:
    chép Titos.sh vào documents/ (mục "Titos" trong Library)
    sh Titos.sh install → installer.sh chạy tách rời (setsid), install.sh trả về ngay
  kpm chạy doFullScan → Library index Titos.sh → on_install (cũng là installer; có khóa nên chỉ một bản chạy)
installer.sh:
  /proc/usid → có phải Voyage không; máy khác, hay firmware hard-float: từ chối
  gói của Voyage tên là oasis2 (soft-float; Titos đã cài tìm bản cập nhật theo tên đó)
  GET releases/latest/download/latest.json (curl của Kindle; chỉ HTTPS, kể cả redirect:
    --proto =https --proto-redir =https; URL gói trong manifest không phải https thì từ chối)
  kiểm tra chỗ trống trên /mnt/us (gói) và /var/local (giải nén)
  tải gói → /mnt/us/.titos-install (tiếp tục được), kiểm tra size + sha256
  /var/local không đủ chỗ (Voyage nào cũng vậy): lấy scripts/kv/store.sh từ gói ra trước, tạo
    /mnt/us/titos-voyage/titos.ext3 (320 MB), mount ở /var/local/titos-store; lỗi sau đó thì umount
    (cáp USB lại là ổ đĩa), ảnh giữ cho lần thử sau; cài xong mới đặt khối vào emergency.sh (store.sh hook)
  giải nén vào /var/local/.titos-install, kiểm tra build trong titos/VERSION
  cài từng thư mục bằng kindle-install.sh của chính gói (titos trước, rồi các app)
  post-update.sh → kindle-setup.sh: /mnt/us/custom
  autostart.sh on (không hỏi)
  mở titos.sh
```

Gói KPM (`system/install/kpm/`):

| Script | Lệnh | Làm gì |
|---|---|---|
| `install.sh` | `;kpm install titos`, `;kpm upgrade` | chép `Titos.sh` vào Library, chạy installer. Titos đã cài thì chỉ dựng lại phần `/mnt/us` |
| `launch.sh` | `;kpm launch titos` | mở Titos (chưa cài thì cài) |
| `uninstall.sh` | `;kpm uninstall titos` | bỏ mục Library, tắt Open at startup. Titos, sách, ghi chú vẫn còn. Có file `TITOS_UNINSTALL` ở gốc ổ Kindle: gỡ hẳn (`installer.sh purge`, §2b) |

Version gói là `1.0.<số commit đã sửa installer>`, nên `;kpm upgrade` mang bản installer mới về.
Bản Titos mới thì đến qua Software update của Titos (`UPDATE.md`). Gói chỉ cho
`kindlepw2` (firmware soft-float); installer tự từ chối máy không phải Voyage. Khi Titos được cài từ gói này,
`kindle-setup.sh` không đăng ký gói kpm "local" cùng id `titos` (gói đó sẽ đè lên bản ghi của gói thật).

Cách khác khi không dùng được ô tìm kiếm: chép `Titos.sh` (tải từ trang) vào `documents/` qua USB.
Phần còn lại chạy y như trên, bắt đầu từ `on_install`.

Ba hook của **một file** `Titos.sh` (sh_integration, `extractor/main.c` và `launcher/main.c`
của KindleModding/sh_integration):

| Hook | Khi nào | Titos làm gì |
|---|---|---|
| `on_install` | Library vừa index file (kpm chép vào, hoặc chép qua USB). sh_integration **chờ** nó xong | chạy installer tách rời, trả về ngay |
| `on_run` | bấm "Titos" trong Library | mở Titos; chưa cài thì cài |
| `on_remove` | xoá "Titos" khỏi Library | tắt Open at startup (Titos, sách, ghi chú vẫn còn) |

sh_integration chỉ đọc header ở **6 dòng đầu**: `#!/bin/sh`, `# Name:`, `# Author:`, `# Icon:` (ảnh
PNG dạng `data:`), `# UseHooks`, `# DontUseFBInk`. `deploy/installer-build.sh` kiểm tra điều này.
sh_integration bản cũ không có hook thì chạy cả file khi bấm vào: dòng cuối của `Titos.sh` làm như
`on_run`.

Máy có Titos mà không qua trang này (cài từ máy tính, hoặc bản cũ lên bằng Software update) cũng
có **Titos** trong Library: `kindle-setup.sh` đặt `documents/Titos.sh` từ `system/library-titos.sh`
(không có `# UseHooks`, chỉ mở Titos khi bấm vào), một lần (xoá rồi thì thôi, dấu ở
`/mnt/us/custom/.titos-library-entry`), và không đặt khi đã có một mục Titos (của gói KPM hay trang cài: `;kpm install titos` ghi đè nó bằng bản đầy đủ).

`on_install` có thể chạy lại (Library index lại, `;kpm upgrade`). Nếu Titos đã cài thì installer chỉ
chạy lại `kindle-setup.sh`, không mở Titos. Bản mới đến bằng Software update của Titos
(`UPDATE.md`), không qua trang này. `on_remove` không tắt tự chạy khi vẫn còn một bản `Titos*.sh` khác
trong `documents/`.

## 2. Tự mở khi khởi động (`system/scripts/autostart.sh`)

`sh /var/local/titos/scripts/autostart.sh on|off|status|purge`. Installer bật nó, không
hỏi. Phần Paperwhite 12 dưới đây là của code chung với `titoetoet/titos`; installer ở đây không cài lên máy đó.

**Yêu cầu từ ổ của Kindle** (mọi máy; `titos.sh` đọc lúc Titos mở lần kế): tạo một file rỗng (hoặc thư
mục) tên `TITOS_AUTOSTART_ON` ở gốc ổ Kindle (cạnh `documents`), rồi mở Titos từ Library. Tắt:
`TITOS_AUTOSTART_OFF` (có cả hai: tắt). Xong thì file bị xoá, kết quả ghi vào `info.log` và
`documents/Titos - open at startup.txt`.
File chỉ được giữ lại khi `autostart.sh` thoát với mã 3 (chưa cắm sạc, xem dưới) để lần mở sau thử lại.
File không xoá được (thư mục có nội dung, ổ chỉ đọc) chỉ được trả lời **một lần**: `titos.sh` ghi
`.autostart-asked` (bật/tắt + ngày của file) và bỏ qua nó ở các lần mở sau.

**Trong Settings → This Kindle → Open at startup** (mọi máy): cùng `autostart.sh on|off`, chạy ở luồng
riêng. Trên Paperwhite 12, bật thì hỏi lại trước (lần đầu ghi rootfs); mã 3 thì báo cắm sạc.

- **Voyage** (và Oasis 2 / Oasis 3): `kmc.conf` của jailbreak chạy `/mnt/us/emergency.sh` ở `framework_ready`.
  File đó có thể là của người khác, nên Titos chỉ giữ **một khối có đánh dấu** gọi
  `/mnt/us/custom/titos-autostart.sh` (chính là `system/emergency.sh`). Khối nằm ngay sau shebang,
  trước mọi `exit` của họ. `off` gỡ khối, file chỉ còn shebang thì xoá file. `emergency.sh` cũ của
  Titos (cả file, từ `mise run kindle:install`) được tính là "on" và được thay bằng khối.
- **Paperwhite 12**: `/mnt/us` chưa đọc được lúc `framework_ready` (`docs/pw12/PORT.md` §7c), nên
  dùng job upstart `/etc/upstart/titos.conf`. Job được ghi lên rootfs **một lần** (lần `on` đầu
  tiên, hoặc khi job đang có là bản cũ không đọc file cờ); sau đó `on`/`off` chỉ tạo/xoá file cờ
  `/var/local/titos/autostart`, không đụng rootfs. Chỉ ghi rootfs khi **đang cắm sạc hoặc pin ≥ 30 %**
  (theo `type` của từng nút `power_supply`: `Mains`/`USB…`/`Wireless` có `online` = 1 là sạc; nút pin —
  `type` `Battery` hoặc tên có "bat" — tính theo `status` `Charging`/`Full` hoặc `capacity`, **không** theo
  `online` của nó, vốn chỉ nói có pin; nút không có `type` không tính; không đọc được pin thì coi như
  không đủ): không đủ thì không làm gì, mã thoát 3. Mỗi lần ghi rootfs đều kiểm tra: `sync`, `mntroot ro`,
  rồi xem `/proc/mounts` đã `ro` chưa, thử lại 5 lần; vẫn `rw` thì ghi `info.log`, để file
  `/var/local/titos/rootfs-writable` (Settings → This Kindle → About báo "System partition: Writable")
  và thoát với mã 1. `purge` gỡ hẳn job khỏi rootfs. Lý do: `docs/pw12/PORT.md` §8.
- Lối thoát vẫn như cũ: có `/mnt/us/DISABLE_LAUNCHER` thì không tự mở. Job của Paperwhite chờ
  `/mnt/us` tới 3 phút; hết 3 phút mà vẫn không đọc được (stale) thì **không mở Titos** (không thấy
  được `DISABLE_LAUNCHER` thì không được coi là không có).

## 2b. Gỡ hẳn Titos (`installer.sh purge`)

Người dùng yêu cầu bằng một file rỗng (hoặc thư mục) tên `TITOS_UNINSTALL` ở gốc ổ Kindle, rồi **bấm
"Titos" trong Library** (mục của trang cài đặt, `Titos.sh`) hoặc `;kpm uninstall titos`. Không có file
đó thì `;kpm uninstall titos` vẫn như cũ (chưa biết kpm có gọi `uninstall.sh` lúc `;kpm upgrade` hay
không, nên gỡ hẳn không bao giờ là mặc định). Qua SSH: `sh /mnt/us/documents/Titos.sh purge`.

Thứ tự, dừng ở bước nào thì chưa có gì bị xoá (trừ bước cuối):

1. Từ chối khi Titos hoặc app của nó đang chạy (`pidof titos`, khoá `/tmp/titos-loop.lock`), hoặc khi
   UI Amazon không chạy (`initctl status lab126_gui`): gỡ lúc đó thì màn hình không còn gì.
2. Lưu dữ liệu của người dùng trong `/var/local` vào `/mnt/us/titos-uninstall-<ngày-giờ>.tar.gz` (đường
   dẫn tính từ `/`, như bản sao lưu của Settings): đúng danh sách `SOURCES` của
   `apps/settings/src/backup.rs` (test kiểm tra hai danh sách khớp) và mọi `<app>/<app>.prefs`; không
   có `ai.toml` (khoá API; trang trong Library nói rõ). Kiểm chỗ trống, ghi `.part` bằng
   `tar -cf - | gzip`, đọc lại (`gzip -dc | tar -tf -`: đủ từng mục, đủ số file)
   rồi mới đổi tên. Chưa có gì tự phục hồi file này (Settings chưa có "Restore").
3. `autostart.sh purge`. Paperwhite 12 có job upstart: phải cắm sạc hoặc pin ≥ 30 % (mã 3: dừng, giữ
   file `TITOS_UNINSTALL` để thử lại); `mntroot ro` thất bại: dừng, bảo khởi động lại.
4. Xoá trên `/mnt/us`: launcher của các app (`Applications/<KPM>/`), `Applications/Titos`, các file của
   Titos trong `custom/` (thư mục chỉ bị xoá khi rỗng), các mục `Titos*.sh` trong Library. Gói kpm
   "local" được gỡ bằng `kpm-app.sh remove` (chỉ chạy trên máy thật, **không có trong test**).
5. Xoá trong `/var/local`: thư mục từng app (tên lấy từ `scripts/app-conf/` và `.prev/.dirs`, chỉ khi
   có file chương trình `<app>/<app>`), rồi `titos/` (kèm `.prev`).

Không đụng: sách, `.metadata.json`, `.reading-states`, `flashcards/`, các bản `titos-backup-*`,
`/var/local/usb-ssh` (dropbear và cờ SSH Wi-Fi của Titos), `titos-install.log`. Kết quả ghi vào
`documents/Titos - uninstall.txt`.

Purge bị từ chối sau khi đã lưu dữ liệu thì file `titos-uninstall-*` vừa tạo bị xoá (dữ liệu vẫn còn
trong `/var/local`). `;kpm uninstall titos` mà purge bị từ chối: kpm vẫn gỡ gói của nó, nên script làm
phần việc cũ (bỏ mục Library, tắt Open at startup) và báo Titos cùng dữ liệu vẫn còn.

## 3. Các file

| File | Gì |
|---|---|
| `system/install/Titos.sh` | khung của scriptlet: header, 3 hook, `@ICON@`, `@INSTALLER@` |
| `system/install/installer.sh` | phần làm việc (install / run / remove) |
| `system/install/icon.png` | icon trong Library (300×400, xám) |
| `system/install/kpm/` | `install.sh`, `launch.sh`, `uninstall.sh` của gói KPM |
| `system/install/index.html` | trang hướng dẫn (HTML thuần, không script, hợp e-ink) |
| `deploy/installer-build.sh` | ghép tất cả vào `target/site/`: `kpm.json`, `.kpkg`, `Titos.sh`, trang (`mise run installer:build`) |
| `.github/workflows/pages.yml` | test, build, đăng GitHub Pages; `release.yml` gọi nó sau mỗi bản |
| `system/scripts/autostart.sh` | bật/tắt tự mở khi khởi động |
| `system/scripts/kindle-setup.sh` | những gì Titos cần trên `/mnt/us`, từ `scripts/kindle/` của bản phát hành |
| `apps/home/dist.sh` | thêm `scripts/kindle/`: custom-mode.sh, kaf-holder.lua, progress, titos-autostart.sh, launcher, titos.conf |
| `apps/settings`: `sys::autostart`, `set_autostart`, `take_welcome` | công tắc Open at startup (This Kindle); `titos/.welcome` của installer cũ thì bật, trừ Paperwhite 12 |
| `tools/test-installer.sh` | test trên host (`mise run installer:test`) |

`kindle-setup.sh` chạy sau **mỗi** deploy và cập nhật (`post-update.sh`), nên `custom-mode.sh` và màn
hình tiến trình trên `/mnt/us/custom` luôn cùng phiên bản với Titos. File được thay bằng file mới
(`mv`, inode khác), không ghi đè lên chỗ cũ: `progress.sh` đang chạy nền vẫn đọc trọn bản cũ.

## 3b. Chữ ký của lần cài đầu (chưa làm)

Lần cài đầu chỉ tin `sha256` trong `latest.json`, mà `latest.json` không có chữ ký: thứ bảo vệ duy nhất
là TLS tới GitHub (từ 2026-12-22 installer chỉ nhận https, cả ở redirect lẫn URL gói). Bản cập nhật thì
Titos tự kiểm chữ ký minisign (`UPDATE.md`). Để lần cài đầu cũng kiểm chữ ký cần:

1. Một bộ kiểm minisign (Ed25519) chạy được trước khi có Titos: binary tĩnh, **hai bản** (soft-float cho
   Oasis 2, hard-float cho Oasis 3 / Paperwhite 12), ví dụ một `titos-verify` nhỏ viết bằng Rust với
   crate `minisign-verify` đang dùng, khoá công khai `deploy/titos-update.pub` nhúng sẵn. `openssl`
   trên Kindle không dùng được cho việc này (không chắc có Ed25519, và minisign ký BLAKE2b của file).
2. Đưa hai binary vào gói KPM (`deploy/installer-build.sh`; `Titos.sh` chép tay qua USB chỉ là một file
   shell nên phải nhúng base64, ~200–400 KB mỗi bản, hoặc bỏ đường chép tay). Installer chọn bản theo
   loader như `platform()`.
3. Installer tải thêm `<gói>.minisig` (đã có tên trong `latest.json`), chạy bộ kiểm với gói, và so
   `build` trong trusted comment (`titos <build> <version>`) với manifest, như `apps/home/src/update.rs`.
   Kiểm không được thì không cài.
4. CI build hai binary đó, và `tools/test-installer.sh` ký gói giả bằng một khoá test (installer cần
   một biến `TITOS_PUBKEY` chỉ cho test, hoặc bộ kiểm nhận khoá qua tham số).

Việc này đụng `deploy/` và `.github/`, nên để riêng.

## 4. Phải thử trên máy thật

Chưa kiểm chứng trên Kindle (2026-12-15). Thứ tự thử:

1. **`;kpm add-repo titoetoet.github.io/titos-voyage/kpm.json`** rồi `;kpm list-repo`: thấy repo "Titos" là
   URL không scheme dùng được. Không được thì thử qua SSH
   `/var/local/kmc/bin/kpm add-repo https://titoetoet.github.io/titos-voyage/kpm.json` để biết lỗi nằm ở ô
   tìm kiếm hay ở chỗ khác.
2. **Cài thật** trên một máy chưa có Titos (hoặc sau khi chuyển `/var/local/titos` và các app đi chỗ khác):
   bấm Install, xem màn hình (FBInk), Titos có mở không, câu hỏi có hiện không, `titos-install.log`.
3. **Open at startup**: bật, reboot, Titos tự mở; tắt, reboot, không mở. Với `emergency.sh` của người khác.
4. **Lỗi**: tắt Wi-Fi giữa lúc tải (tiếp tục được khi bấm Titos), máy đầy, xoá "Titos" khỏi Library.

## 5. An toàn và giới hạn

- Gói KPM và `Titos.sh` chạy bằng root: đó là cách kpm và sh_integration chạy mọi gói và scriptlet.
  Repo KPM chỉ đăng từ repo này qua GitHub Pages.
- Lần cài đầu chỉ kiểm tra **sha256** trong `latest.json`, tải qua HTTPS từ GitHub. Chữ ký minisign
  chưa kiểm tra được bằng shell trên Kindle. Từ lần cập nhật đầu tiên trở đi, Titos kiểm tra chữ ký như
  `UPDATE.md` §6.
- GitHub Pages: repo public, và một lần trong Settings → Pages chọn Source = **GitHub Actions**.
- Đưa gói vào repo chính thức (`repo.kindlemodding.org`, KPM mặc định có sẵn) thì bỏ được dòng
  `add-repo`: chỉ còn `;kpm install titos`. Việc đó tuỳ maintainer của KindleModding.
