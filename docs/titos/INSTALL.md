# Cài Titos ngay trên Kindle (KPM)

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
;kpm install titos ── kpm tải titos_1.0.N_kindlehf-kindlepw2.kpkg (đường dẫn tương đối so với kpm.json)
  giải nén vào /mnt/us/kmc/kpm/packages/titos/, chạy install.sh trong thư mục đó:
    chép Titos.sh vào documents/ (mục "Titos" trong Library)
    sh Titos.sh install → installer.sh chạy tách rời (setsid), install.sh trả về ngay
  kpm chạy doFullScan → Library index Titos.sh → on_install (cũng là installer; có khóa nên chỉ một bản chạy)
installer.sh:
  /proc/usid → máy có được hỗ trợ không (Oasis 2, Oasis 3, Paperwhite 12)
  /lib/ld-linux-armhf.so.3 → oasis3 (hard-float) | /lib/ld-linux.so.3 → oasis2 (soft-float):
    gói theo ABI của firmware, không theo model (không có loader nào: theo model)
  GET releases/latest/download/latest.json (curl của Kindle, HTTPS)
  kiểm tra chỗ trống trên /mnt/us (gói) và /var/local (giải nén)
  tải gói → /mnt/us/.titos-install (tiếp tục được), kiểm tra size + sha256
  giải nén vào /var/local/.titos-install, kiểm tra build trong titos/VERSION
  cài từng thư mục bằng kindle-install.sh của chính gói (titos trước, rồi các app)
  post-update.sh → kindle-setup.sh: /mnt/us/custom
  autostart.sh on (không hỏi; Paperwhite 12: job upstart lần đầu, rootfs ro lại có kiểm tra)
  mở titos.sh
```

Gói KPM (`system/install/kpm/`):

| Script | Lệnh | Làm gì |
|---|---|---|
| `install.sh` | `;kpm install titos`, `;kpm upgrade` | chép `Titos.sh` vào Library, chạy installer. Titos đã cài thì chỉ dựng lại phần `/mnt/us` |
| `launch.sh` | `;kpm launch titos` | mở Titos (chưa cài thì cài) |
| `uninstall.sh` | `;kpm uninstall titos` | bỏ mục Library, tắt Open at startup. Titos, sách, ghi chú vẫn còn |

Version gói là `1.0.<số commit đã sửa installer>`, nên `;kpm upgrade` mang bản installer mới về.
Bản Titos mới thì đến qua Software update của Titos (`UPDATE.md`). Gói chỉ có shell, chạy được trên cả
`kindlehf` lẫn `kindlepw2`; installer tự từ chối máy không hỗ trợ. Khi Titos được cài từ gói này,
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

`sh /var/local/titos/scripts/autostart.sh on|off|status|purge`. Gọi từ Settings → This Kindle →
**Open at startup**, và từ installer (bật, không hỏi).

- **Oasis 2 / Oasis 3**: `kmc.conf` của jailbreak chạy `/mnt/us/emergency.sh` ở `framework_ready`.
  File đó có thể là của người khác, nên Titos chỉ giữ **một khối có đánh dấu** gọi
  `/mnt/us/custom/titos-autostart.sh` (chính là `system/emergency.sh`). Khối nằm ngay sau shebang,
  trước mọi `exit` của họ. `off` gỡ khối, file chỉ còn shebang thì xoá file. `emergency.sh` cũ của
  Titos (cả file, từ `mise run kindle:install`) được tính là "on" và được thay bằng khối.
- **Paperwhite 12**: `/mnt/us` chưa đọc được lúc `framework_ready` (`docs/pw12/PORT.md` §7c), nên
  dùng job upstart `/etc/upstart/titos.conf`. Job được ghi lên rootfs **một lần** (lần `on` đầu
  tiên, hoặc khi job đang có là bản cũ không đọc file cờ); sau đó `on`/`off` chỉ tạo/xoá file cờ
  `/var/local/titos/autostart`, không đụng rootfs. Mỗi lần ghi rootfs đều kiểm tra: `sync`, `mntroot ro`,
  rồi xem `/proc/mounts` đã `ro` chưa, thử lại 5 lần; vẫn `rw` thì ghi `info.log`, để file
  `/var/local/titos/rootfs-writable` (Settings → This Kindle → About báo "System partition: Writable")
  và thoát với mã 1. `purge` gỡ hẳn job khỏi rootfs. Lý do: `docs/pw12/PORT.md` §8.
- Lối thoát vẫn như cũ: có `/mnt/us/DISABLE_LAUNCHER` thì không tự mở.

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
| `apps/settings`: `sys::autostart`, `set_autostart`, `take_welcome` | công tắc; câu hỏi lần đầu chỉ khi có `titos/.welcome` (installer không còn ghi) |
| `tools/test-installer.sh` | test trên host (`mise run installer:test`) |

`kindle-setup.sh` chạy sau **mỗi** deploy và cập nhật (`post-update.sh`), nên `custom-mode.sh` và màn
hình tiến trình trên `/mnt/us/custom` luôn cùng phiên bản với Titos. File được thay bằng file mới
(`mv`, inode khác), không ghi đè lên chỗ cũ: `progress.sh` đang chạy nền vẫn đọc trọn bản cũ.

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
