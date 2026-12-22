# Tự cập nhật Titos

Thiết kế 2026-12-12, **đã làm** cùng ngày (bước 1–4 của §9; xem §0 cho những gì khác thiết kế).
Một gói cho **cả hệ thống**: Titos (`/var/local/titos`) và các app trên crate ui (Settings, Notes,
Calendar…, `/var/local/<app>`), một phiên bản chung. Nhiều máy: §10.

## 0. Cách dùng và những gì đã làm

**Phát hành** (trên PC):

```sh
TITOS_RELEASE_NOTES="Một dòng cho người dùng." MISE_ENV=kv mise run titos:release   # titos:gate, dist, apps:dist, tar.gz, ký, latest.json
mise run titos:publish   # GitHub Releases của titoetoet/titos-voyage (TITOS_RELEASE_DEST trong mise.toml; hoặc host:/srv/titos/)
```

Hoặc Actions → Release → Run workflow (`.github/workflows/release.yml`): cùng các bước, chia thành job
`build` (test, build, đóng gói; không có khóa, không có quyền ghi) và job `publish` (chỉ minisign và
gh, trong Environment `release`: bấm Approve **sau** khi build và test xong).

- **Chặn phát hành nhầm** (2026-12-22): `titos:release` từ chối khi HEAD không phải `origin/main` vừa
  fetch (`deploy/release-guard.sh`; `TITOS_RELEASE_DIRTY=1` để thử, và gói thử thì `titos:publish`
  không đưa lên GitHub). `titos:publish` đọc `latest.json` đang phát hành và từ chối nếu build không
  **cao hơn**, hoặc khi không đọc được (`TITOS_PUBLISH_FIRST=1` cho lần đầu ở một chỗ mới;
  `TITOS_PUBLISHED_MANIFEST` = đường dẫn hay URL khác để đọc). Build thấp hơn mà thành "latest" thì mọi
  Kindle im lặng báo đã là bản mới nhất.
- **Chỉ Voyage** (2026-12-22): `titos:release` từ chối khi không chạy với `MISE_ENV=kv`
  (`deploy/voyage-only.sh`), `titos:publish` từ chối mọi gói khác `oasis2`. Tên `oasis2` giữ nguyên: Titos đã cài
  trên Voyage tìm gói theo tên đó (`version::PLATFORM`).
- **`titos:gate`**, phải qua trước khi đóng gói: lint (shellcheck, actionlint), `titos:test` (có
  `tools/test-titos-sh.sh`), `apps:test`, `installer:test`, `release:test` (các script ở mục này, không
  cần mạng hay khóa thật), `titos:smoke`. `dist.sh` và `app-dist.sh` còn chạy `sh -n` mọi script sẽ lên
  máy (`deploy/check-scripts.sh`).
- **`target/` của chính checkout này**: các script build/đóng gói (`deploy/target.sh`: `build.sh`,
  `dist.sh`, `app-dist.sh`, `titos-package.sh`) lấy binary từ `<repo>/target` và từ chối khi
  `CARGO_TARGET_DIR` (hay `CARGO_BUILD_TARGET_DIR`) được đặt, hoặc khi `target` là symlink: cargo sẽ
  build ở chỗ khác và gói nhận binary cũ, hoặc binary của một worktree khác. Bỏ biến đó / xóa link.
- `titos:release` chạy gate, rồi build, rồi đóng gói **lần lượt** (smoke hỏng khi bản build chéo chạy bên
  cạnh). Tag của bản phát hành đặt vào đúng commit đã build (`commit` trong `titos-….json`), không phải
  đầu `main` lúc đăng. `titos:deploy` (`deploy/titos-deploy.sh`) mở lại Titos dù bước nào hỏng.
- **Đồ tải về** (thư viện dựng sẵn của Plato, nguồn FreeType/HarfBuzz/MuPDF, bộ cài mise, minisign) có
  sha256 ghi trong script dùng nó, kiểm tra cả khi lấy từ cache (`deploy/fetch.sh`). Action ghim theo
  commit, công cụ trong `mise.toml` theo phiên bản đầy đủ.

- Khóa ký: bí mật `~/.config/titos/titos-update.key` (`TITOS_SIGN_KEY` trong `mise.toml`, ngoài
  repo), công khai `deploy/titos-update.pub` (nhúng vào Titos lúc build). Khóa tạo không có mật khẩu;
  đặt mật khẩu mà không đổi khóa: `minisign -C -s ~/.config/titos/titos-update.key`. **Sao lưu khóa
  bí mật**: mất nó thì Kindle không nhận bản nào nữa (phải deploy bằng tay một bản có khóa mới).
- Version: `version` trong `apps/home/Cargo.toml`, build = 1574 + `git rev-list --count HEAD` (lịch sử gộp thành một commit sau bản b1574), commit
  (`-dirty` nếu cây chưa commit; `titos:release` từ chối trừ khi `TITOS_RELEASE_DIRTY=1`). Ghi trong
  `dist/VERSION` và nhúng vào binary (`apps/home/src/version.rs`, About hiện nó).
- `titos:release` = `deploy/titos-package.sh` (tarball + `titos-….json` mô tả nó, không cần khóa;
  `mise run titos:package`) rồi `deploy/titos-sign.sh` (kiểm tra gói đúng là file đã đóng, ký, thử lại
  chữ ký với `deploy/titos-update.pub`, viết manifest).
- `target/titos-release/`: `titos-<ver>-b<build>-oasis2.tar.gz`, `.minisig` (trusted comment
  `titos oasis2 <build> <version>`), `latest.json` (hoặc `beta.json` với
  `TITOS_RELEASE_CHANNEL=beta`; kênh beta chỉ với server riêng). Manifest có thêm `unpacked` (KB khi
  giải nén trên ext3).
- **Gói gộp**: tarball có `titos/` (dist của Titos, có `VERSION`) và một thư mục cho mỗi app của
  `apps/multicall` (`settings/`, `notes/`…, từ `apps/<app>/dist`, `mise run apps:dist`).
  `titos-package.sh` từ chối dist của commit khác HEAD và dist app cũ hơn dist của Titos. File giống nhau giữa các thư mục (font,
  thư viện, binary `titos-apps` chung) là hard link trong tarball (`deploy/release-link.py`), nên
  gói chỉ lớn hơn vài MB và giải nén trên Kindle chỉ tốn một lần. Việc `app-deploy.sh` làm từ PC
  cho mỗi app nằm trong `titos/scripts/`: `app-conf/<app>.conf` (CLEANUP, KPM), `kpm/<app>.sh`,
  `kpm-app.sh`; mục menu Applications của Titos (`TITOS_APP`) đã nằm trong `titos/apps/`.
  `TITOS_RELEASE_APPS=""` cho gói chỉ có Titos.

**Trên Kindle**: `[update] url` trong `titos.toml` (để trống = tắt cập nhật), `channel`,
`daily-check`. Settings → This Kindle → **Software update** (hiện build đang chạy): Settings ghi
`/tmp/titos_software_update` rồi thoát về Titos; Titos tìm, hỏi tải, tải nền (vẫn đọc được), hỏi cài,
thoát và `titos.sh` cài. **Previous version** hiện khi có `.prev`. Kiểm tra hằng ngày khi Titos khởi
động có Wi-Fi hoặc khi Wi-Fi nối: chỉ báo bằng một thông báo, không tự tải. (Menu chính của Titos cũng
có hai mục này nhưng hiện không có đường mở menu đó.)

**Đã thử trên Kindle (2026-12-12)**, server là `python3 -m http.server` trên PC qua đường hầm
`ssh -R 8765:127.0.0.1:8765 kindle` (tường lửa PC chặn Kindle gọi vào qua USB), `url =
"http://127.0.0.1:8765/"`: 377 → 378 qua Settings (tải 26 MB ~15 s, cài ~16 s, tự xác nhận); Previous
version 378 → 377 (~2 s); bản 379 cố tình crash (`titos` là script `exit 1`) ⇒ crash 2 lần rồi tự về
377 (~4 s), build 379 vào `skip_build`. **Gói gộp** (Titos + 9 app, 30 MB, 55 MB giải nén): 378 → 380
qua Settings (tải ~20 s, cài ~53 s: phần lớn là so từng file để hard link `.prev`), Previous version
380 → 378 cả 10 thư mục (~7 s, lại 96 MB trống); bản 381 crash ⇒ tự về 378 cả 10 thư mục (~5 s). Bản thử: `TITOS_BUILD=N apps/home/dist.sh`, rồi
`TITOS_RELEASE_DIRTY=1 TITOS_RELEASE_OUT=… mise x -- deploy/titos-release.sh` (`TITOS_RELEASE_DIST` cho một dist sửa tay).

Khác với thiết kế bên dưới:

- Lối vào ở app Settings (This Kindle), việc tải và kiểm tra vẫn trong Titos; cấu hình chỉ sửa tay
  trong `titos.toml`. Thay "dấu trên Home" là một thông báo.
- Cài bằng `scripts/install-update.sh` (titos.sh chạy bản chép ở `/tmp`): xóa `.prev` của lần trước
  (của Titos và các app trong `.prev/.dirs`), kiểm tra chỗ, giải nén **ngay trên `/var/local`**
  (`titos/.update-stage`; tmpfs `/var` chỉ còn ~55 MB, không đủ), rồi cài Titos trước, từng app sau
  bằng `kindle-install.sh` (`KINDLE_INSTALL_FROM`: thư mục đã giải nén, chỉ đổi tên), mỗi thư mục
  giữ bản cũ trong `<thư mục>/.prev`; `titos/.prev/.dirs` liệt kê các thư mục. Một app cài hỏng ⇒
  `rollback.sh` trả lại tất cả những gì đã cài: không bao giờ Titos mới với app cũ. Bị ngắt
  giữa chừng (mất điện): `titos/.update-installing` còn đó ⇒ `titos.sh` khi khởi động trả lại tất cả
  như vậy (app được ghi vào `.dirs` trước khi cài; `.update-pending` ghi trước khi bỏ dấu). Gói cũ chỉ có
  Titos (không có `titos/VERSION`) vẫn cài được. `rollback.sh` trả lại các app trong `.dirs` rồi
  Titos. Khởi động, `titos.sh` khôi phục `.deploy-items` của Titos và của mọi thư mục bên cạnh.
- Rescue: lựa chọn **Previous version** có mã 14 (13 đã là Amazon UI).
- Kiểm tra lại chữ ký ngay trước khi cài (file nằm trên `/mnt/us`, PC ghi được).
  Chữ ký được giữ cùng bản đã tải, nên bước này chỉ đọc đĩa (trong thread nền), không cần mạng.
- Mở một app là Titos thoát: bản đang tải hoặc đã tải xong được ghi vào `update-state.json`
  (`pending`). `curl` chết theo Titos; Titos mở lại thì tải tiếp khi có Wi-Fi, hoặc báo (tối đa mỗi
  ngày một lần) là bản đó sẵn sàng cài.
- `/tmp/titos_update_result` cho Titos biết kết quả (`updated`, `update-failed`,
  `rolled-back VERSION BUILD COMMIT`); build bị trả lại được ghi vào `update-state.json` và kiểm
  tra hằng ngày bỏ qua nó.

Code: `apps/home/src/update.rs`, `version.rs`; `system/titos.sh` (`install_update`, `roll_back`,
khôi phục `.deploy-items` lúc khởi động); `deploy/kindle-install.sh` (`KINDLE_INSTALL_STAGE`,
`_KEEP`, `_NEED`); `system/scripts/rollback.sh`, `post-update.sh`; `deploy/titos-release.sh`
(`titos-package.sh`, `titos-sign.sh`), `release-guard.sh`, `titos-publish.sh`, `release-link.py`; `system/scripts/install-update.sh`; `apps/rescue`. Test:
`mise run titos:test-sh` (9 tình huống cập nhật, 3 với một app),
`cargo test -p titos update::`.

Mục tiêu: một bản Titos mới phát hành ở một chỗ (GitHub Releases hoặc server riêng) tới được
Kindle mà không cần máy tính hay SSH, và **không bao giờ làm Kindle kẹt**: tải hỏng, sai chữ ký,
hết chỗ, mất điện giữa chừng hay bản mới crash ngay khi mở đều phải để lại một Titos chạy được.

## 1. Những gì đã có

- `deploy/kindle-install.sh`: khóa deploy, kiểm tra chỗ trên `/var/local`, chép bản mới cạnh bản
  cũ, dừng app, đổi tên từng mục, lỗi thì trả lại bản cũ, bị ngắt thì lần sau khôi phục
  (`.deploy-items`). Không đụng `titos.toml`, `info.log`, `.metadata.json`. Auto update dùng lại
  đúng script này.
- `system/titos.sh`: vòng lặp chạy Titos, đọc cờ trong `/tmp` khi Titos thoát (`/tmp/titos_deploy`,
  hand-off…), đếm crash (3 lần trong 60 s ⇒ `titos-rescue`).
- `curl` có TLS, Titos đã gọi nó (`apps/home/src/web.rs`, `feeds.rs`, `crates/ui/src/ai.rs`).
- `dist/` ~46 MB: `titos` 23 MB, `fonts` 15 MB, `titos-rescue` 3,6 MB, còn lại nhỏ.

## 2. Tổng quan

```
PC: mise run titos:release
    dist/ ─► titos-<ver>.tar.gz + .minisig ─► latest.json ─► GitHub Release / server riêng

Kindle:
  Titos ── (Wi-Fi, ≤ 1 lần/ngày, hoặc nút "Check for updates")
     │  GET <base>/latest.json  → version mới hơn?  → báo trên Home / Settings
     │  người dùng bấm "Update"
     │  GET tarball → /mnt/us/.titos-update/  (tiếp tục được: curl -C -)
     │  kiểm tra size, sha256, chữ ký minisign, version trong chữ ký
     │  ghi /tmp/titos_update, thoát (status 0)
  titos.sh thấy /tmp/titos_update
     │  gzip -dc | sh scripts/kindle-install.sh /var/local/titos titos apps   (giữ bản cũ ở .prev)
     │  chạy scripts/post-update.sh của bản mới (nếu có)
     │  ghi .update-pending
     └─ exec sh titos.sh   (titos.sh MỚI)
  Titos mới vẽ xong Home ⇒ xóa .update-pending
  Crash 2 lần khi còn .update-pending ⇒ titos.sh trả lại .prev, báo lỗi trên Home
```

Điểm chính: **không có process nào tự thay chính nó khi đang chạy.** Titos chỉ tải và kiểm tra;
việc cài làm trong `titos.sh` *sau khi* Titos đã thoát, đúng chỗ `/tmp/titos_deploy` đang được xử lý.
Không cần `setsid`, không cần kill Titos, không giữ fd của `/tmp/kindle-deploy.lock` khi bật lại
Titos (lock nằm trong process `kindle-install.sh`, tự đóng khi nó thoát).

## 3. Phát hành (`mise run titos:release`)

1. `titos:gate` (§0), `titos:dist`, `apps:dist`.
2. Version: `TITOS_VERSION` (vd. `0.4.0`) cộng số build tăng dần `TITOS_BUILD` (vd. `git rev-list
   --count HEAD`). So sánh trên máy **chỉ dùng `build`** (một số nguyên), `version` để hiển thị.
   Nhúng vào binary lúc build (`env!`), và ghi `dist/VERSION` (`<version> <build> <git sha>`) cho
   script đọc.
3. `deploy/kindle-install.sh` vào `dist/scripts/` (hiện nó được `scp` riêng): bản trên máy luôn có
   script cài của chính nó.
4. `tar -C dist -czf titos-<ver>.tar.gz --exclude titos.toml … .` (cùng danh sách exclude với
   `titos:deploy`). Nén ~20 MB.
5. Ký: `minisign -S -s $TITOS_SIGN_KEY -m titos-<ver>.tar.gz -t "titos <build> <version>"`. Khóa bí
   mật **ngoài repo** (đường dẫn trong biến môi trường; mất máy thì đổi khóa, xem §6). Trusted
   comment chứa `build`: chống tải lại một bản cũ có chữ ký thật (downgrade).
6. `latest.json`:
   ```json
   {
     "version": "0.4.0",
     "build": 1234,
     "url": "titos-0.4.0.tar.gz",
     "size": 20971520,
     "sha256": "…",
     "minisig": "titos-0.4.0.tar.gz.minisig",
     "notes": "Một dòng cho người dùng.",
     "min_build": 0
   }
   ```
   `url`/`minisig` tương đối so với chỗ của `latest.json` (hoặc URL đầy đủ). `min_build`: bản đang
   chạy thấp hơn thì không tự cập nhật được (khi đổi định dạng cài đặt), báo "cập nhật bằng tay".
7. Đẩy lên:
   - GitHub: `gh release create v0.4.0 titos-0.4.0.tar.gz{,.minisig} latest.json`. Base URL:
     `https://github.com/<owner>/<repo>/releases/latest/download/`. Link tải không tính vào giới
     hạn API, nhưng **repo phải public** (AGPL thì source cũng phải công khai). Có redirect sang
     `objects.githubusercontent.com`: curl cần `-L`.
   - Server riêng: `rsync` ba file lên bất kỳ chỗ nào phục vụ file tĩnh. `latest.json` cache ngắn
     (`Cache-Control: max-age=300`).
   - Kênh beta: `beta.json` cạnh `latest.json`, cùng định dạng.

Trên máy chỉ có **một base URL**, nên đổi GitHub ↔ server riêng là đổi một dòng cấu hình.

## 4. Trên Kindle: kiểm tra và tải (Rust, trong Titos)

Module mới `apps/home/src/update.rs` (hoặc `crates/ui` nếu sau này các app khác dùng).

Cấu hình trong `titos.toml`:

```toml
[update]
check = "daily"        # "daily" | "manual"
channel = "stable"     # "stable" → latest.json, "beta" → beta.json
url = "https://github.com/<owner>/<repo>/releases/latest/download/"
```

- **Kiểm tra**: khi Wi-Fi vừa nối và lần trước đã quá 24 h (giờ lưu trong `.metadata.json` hoặc
  file riêng), hoặc khi bấm *Check for updates*. `curl -fsSL --max-time 20`, JSON nhỏ (giới hạn
  64 KB). Có bản mới ⇒ một dòng trên Home (thẻ/nhãn nhỏ) và trong Settings. **Không bao giờ tự cài.**
- **Điều kiện trước khi tải/cài**: pin ≥ 30 % hoặc đang sạc; `/mnt/us` không ở chế độ USB drive;
  `/mnt/us` còn ≥ 2 × `size`; `/var/local` còn đủ (xem §5.3, kiểm tra trước để báo sớm, script cài
  vẫn kiểm tra lại).
- **Tải** vào `/mnt/us/.titos-update/` (rộng; tarball chỉ là một file nên FAT không làm hỏng quyền
  file). `curl -fL -C - -o titos-<ver>.tar.gz.part`, đủ `size` thì đổi tên. Thanh tiến độ từ kích
  thước file. Mất Wi-Fi ⇒ lần sau tải tiếp.
- **Kiểm tra**: `size` đúng, `sha256` đúng, chữ ký minisign đúng với **khóa công khai nhúng trong
  binary** (crate `minisign-verify`, Rust thuần, nhỏ), và `build` trong trusted comment trùng
  manifest và lớn hơn bản đang chạy. Sai bất kỳ điều gì ⇒ xóa file, báo lỗi, không cài.
- **Giao cho `titos.sh`**: ghi `/tmp/titos_update` (một dòng: đường dẫn tarball đã kiểm tra), lưu
  trạng thái đang mở (như khi quit bình thường), thoát với status 0. Màn hình: "Đang cập nhật…"
  (e-ink giữ hình này trong lúc cài).

## 5. Trên Kindle: cài (`titos.sh`, `kindle-install.sh`)

### 5.1 `titos.sh`

Thêm vào chỗ xử lý khi Titos thoát, trước nhánh "Quit on purpose":

```sh
if [ -e /tmp/titos_update ] ; then
	PKG=$(cat /tmp/titos_update) ; rm -f /tmp/titos_update
	echo "--- update $PKG $(date)" >> info.log
	if gzip -dc "$PKG" | KINDLE_INSTALL_KEEP=.prev sh scripts/kindle-install.sh "$WORKDIR" titos apps >> info.log 2>&1 ; then
		[ -f scripts/post-update.sh ] && sh scripts/post-update.sh >> info.log 2>&1
		cat VERSION > .update-pending
		rm -f "$PKG"
		sync
		exec sh ./titos.sh        # titos.sh mới; watcher (usb-ssh, power-watch) dừng/bật lại như deploy
	fi
	echo "--- update failed: still $(cat VERSION)" >> info.log
	echo failed > /tmp/titos_update_result
	continue
fi
```

- `exec` thay shell bằng `titos.sh` mới: file cũ đã bị đổi tên nhưng shell đang đọc vẫn giữ inode
  cũ, an toàn. Trước `exec` phải dừng các watcher như nhánh deploy đang làm, để bản mới bật lại
  bằng script mới.
- `post-update.sh` thay cho các lệnh dọn dẹp đang nằm trong task `titos:deploy` (xóa
  `apps/browser.sh`, `keyboard-layouts`…). `titos:deploy` cũng gọi nó, để hai đường cài giống nhau.

### 5.2 Giữ bản cũ (`KINDLE_INSTALL_KEEP`)

Hiện `kindle-install.sh` xóa `.deploy-old` ngay sau khi đổi. Thêm tùy chọn: có
`KINDLE_INSTALL_KEEP=.prev` thì đổi tên `.deploy-old` thành `.prev` (xóa `.prev` cũ trước). Không
đặt (như `titos:deploy`) thì giữ nguyên hành vi hiện tại.

`.prev` chỉ chứa các **mục đã bị thay** (không có `titos.toml`, `info.log`…), nên đủ để trả lại.

### 5.3 Chỗ trên `/var/local` (232 MB)

Lúc cài cần: bản đang chạy (46 MB) + bản mới (46 MB) + `.prev` cũ (xóa đầu tiên). Sau khi cài,
`.prev` chiếm tới 46 MB. Giảm bằng hard link: sau khi đổi, file nào trong `.prev` giống hệt (`cmp`)
file mới thì `ln -f` sang file mới (cùng cách `kindle-dedupe.sh`). Font, thư viện, icon thường không
đổi ⇒ `.prev` thật sự chỉ tốn ~27 MB (`titos` + `titos-rescue`). Không đủ chỗ cho `.prev` ⇒ vẫn cài,
không giữ bản cũ, ghi vào log (rollback tự động khi đó không có, chỉ còn rescue screen).

(2026-12-22) `install-update.sh`: còn đủ chỗ mà không cần xoá `.prev` thì giải nén **trước**, giải nén
xong mới xoá `.prev` cũ (gói hỏng ⇒ vẫn còn bản để quay lại). Chỉ khi thiếu chỗ mới tính tới `.prev`,
và chỉ tính những file mà **mọi** hard link đều nằm trong `.prev` (`stat -c %h`, như `prev_kb` trong
`update.rs`): `du -sk` đếm cả file hard link sang bản đang chạy, xoá chúng không giải phóng gì, nên
trước đây máy gần đầy vẫn qua kiểm tra, mất `.prev` rồi giải nén thất bại.

Cuối cùng chạy `kindle-dedupe.sh` như sau mỗi deploy (nó đi kèm trong `dist/scripts/`).

**Chỗ đặt bản giải nén tạm**: `kindle-install.sh` giải nén vào `/var/tmp` (tmpfs), có thể không đủ
cho 46 MB. Phải đo trên máy (`df -k /var/tmp`) trước khi chọn. Phương án dự phòng: giải nén thẳng
vào `$APP/.deploy-new` (cùng phân vùng, không chép hai lần), cần sửa `kindle-install.sh` cho phép
`KINDLE_INSTALL_STAGE` nằm trên `/var/local`. **Không** giải nén lên `/mnt/us` (FAT: mất bit thực
thi, symlink).

### 5.4 Kiểm tra bản mới chạy được (rollback)

- `.update-pending` (chứa version mới) có mặt ⇒ bản mới chưa được xác nhận.
- Titos mới vẽ xong Home lần đầu (sau khi load cài đặt, thư viện) ⇒ xóa `.update-pending`, hiện một
  lần "Đã cập nhật lên 0.4.0" (đọc `notes` đã lưu).
- `titos.sh`: crash khi `.update-pending` còn đó ⇒ ngưỡng là **2 lần** (không đợi 3 lần rồi rescue).
  Tới ngưỡng và có `.prev` ⇒ đổi các mục trong `.prev` trở lại (cùng cách đổi tên của
  `kindle-install.sh`), xóa `.update-pending`, ghi `/tmp/titos_update_result` = `rolled-back <ver>`,
  `exec sh ./titos.sh`. Titos cũ đọc cờ đó và báo "Bản 0.4.0 lỗi, đã quay lại 0.3.9", và **bỏ qua
  build đó** khi kiểm tra cập nhật (lưu `skip_build`).
- (2026-12-22) Không chỉ crash nhanh: mỗi lần mở bản chưa xác nhận được đếm **trước khi mở** trong
  `.update-starts` (`SỐ VERSION`, nằm trên `/var/local` nên còn sau khi tắt nguồn). Lần mở không tới
  được khung hình đầu vì crash, vì treo (`titos.sh` tự `kill -9` khi `.update-pending` vẫn còn và
  Titos **im lặng** `CONFIRM_WAIT` = 180 s, hoặc đã chạy `CONFIRM_MAX` = 900 s: Titos ghi
  `/tmp/titos_starting` giữa các bước chậm lúc mở — sau khi dựng context, sau khi bật Wi-Fi,
  `update::still_starting` — nên một lần mở chỉ lâu không bị coi là treo; import sách vừa chép qua USB
  chạy ở luồng riêng sau khung hình đầu, không tính vào), hay vì người dùng giữ nút nguồn, đều tính; tới lần thứ 2 thì trả bản cũ,
  kể cả ngay lúc `titos.sh` khởi động sau khi máy bật lại. Lần mở mà Titos tự thoát (USB drive, app,
  "Stale file handle" của Paperwhite) không tính. Bản đã xác nhận mà vẫn crash: màn hình cứu hộ sau
  3 lần chạy liên tiếp crash trong vòng 120 s kể từ lúc mở (trước đây "3 lần trong 60 s", nên bản
  crash 25 s sau mỗi lần mở không bao giờ tới màn hình cứu hộ).
- Không có `.prev` ⇒ đường cũ: rescue screen. Thêm vào rescue một lựa chọn *Previous version* khi
  `.prev` tồn tại (cho cả trường hợp bản mới chạy nhưng có lỗi người dùng thấy được). Settings cũng
  có nút này.

### 5.5 Mất điện / bị ngắt

| Lúc bị ngắt | Kết quả |
|---|---|
| Đang tải | file `.part` còn đó, lần sau tải tiếp |
| Sau khi ghi `/tmp/titos_update`, trước khi cài | `/tmp` mất khi khởi động lại: Titos cũ chạy, tarball đã kiểm tra vẫn ở `/mnt/us`; kiểm tra lại rồi cài lại được |
| Đang giải nén / chép `.deploy-new` | bản cũ chưa bị đụng (đã có trong `kindle-install.sh`) |
| Đang đổi tên | lần cài/deploy sau khôi phục mục thiếu từ `.deploy-items` (đã có). **Cần thêm**: `titos.sh` chạy bước khôi phục này khi khởi động, nếu không thì lần khởi động ngay sau có thể thiếu `titos`. |
| Sau khi đổi xong, trước khi xác nhận | `.update-pending` còn: §5.4 |

## 6. Bảo mật

- Titos chạy root: ai đưa được tarball lên máy là chạy được code root. Vì thế **chữ ký là bắt
  buộc**, sha256 chỉ để phát hiện tải hỏng. Chiếm được tài khoản GitHub hay server mà không có khóa
  ký thì không cài được gì.
- HTTPS vẫn dùng (curl kiểm tra chứng chỉ, không `-k`), nhưng không dựa vào nó.
- Chống downgrade: `build` nằm trong trusted comment (đã ký), phải lớn hơn bản đang chạy.
- Khóa ký: một cặp minisign, bí mật giữ ngoài repo (có mật khẩu). Mất hoặc lộ khóa: phát hành một
  bản (ký bằng khóa cũ nếu còn) nhúng khóa công khai mới; mất hẳn khóa thì cập nhật bằng tay qua
  SSH/USB. Có thể nhúng sẵn **hai** khóa công khai (chính và dự phòng, khóa dự phòng cất offline).
- Không tải gì từ địa chỉ do manifest chỉ sang host khác ngoài base URL, trừ redirect của GitHub.

## 7. Giao diện

- Settings → nhóm hệ thống: "Titos 0.3.9 (build 1200)", *Check for updates*, *Update to 0.4.0*
  (kèm `notes` và dung lượng), *Previous version* (khi có `.prev`), tùy chọn kiểm tra hằng ngày /
  thủ công, kênh stable/beta.
- Home: khi có bản mới, một dấu nhỏ ở mục Settings của thanh dưới (không thêm thẻ chiếm chỗ).
- Trong lúc tải: thanh tiến độ, có thể hủy, Titos vẫn dùng được (tải trong thread nền, đọc sách
  bình thường).
- Lỗi nói rõ: "Không đủ chỗ: cần thêm 12 MB", "Chữ ký không hợp lệ: không cài", "Pin dưới 30 %".

## 8. Thử nghiệm

Emulator không chạy `titos.sh` hay `kindle-install.sh`, nên phần cài phải thử trên máy thật.

- **Rust** (`titos:test`): đọc manifest, so `build`, kiểm tra chữ ký (khóa thử nghiệm, chữ ký đúng /
  sai / trusted comment sai build), điều kiện pin/chỗ.
- **Shell** (`titos:test-sh`): `kindle-install.sh` với `KINDLE_INSTALL_KEEP`, hard link `.prev`,
  rollback trong `titos.sh` (giả lập `./titos` bằng script `exit 1`).
- **Trên máy**, base URL là `python3 -m http.server` trên PC qua Wi-Fi, ký bằng khóa thử nghiệm:
  1. cập nhật bình thường, kiểm tra `titos.toml`, sách đang mở, launcher app khác còn nguyên;
  2. tắt Wi-Fi giữa lúc tải, bật lại, tải tiếp;
  3. tarball bị sửa một byte; chữ ký của khóa khác; manifest có build cũ hơn;
  4. `/var/local` gần đầy;
  5. bản mới cố tình crash lúc mở (`TITOS_TEST_CRASH=1` trong bản thử) ⇒ tự quay lại bản cũ;
  6. `kill -9` `kindle-install.sh` lúc đang đổi tên, rồi khởi động lại máy.
- Giữ `titos:deploy` như hiện tại cho phát triển; auto update chỉ cho bản phát hành.

## 9. Các bước làm

1. **Phát hành**: `VERSION` nhúng trong binary, `kindle-install.sh` và `post-update.sh` trong
   `dist/scripts/`, task `titos:release` (tar.gz, minisign, `latest.json`, `gh release` hoặc rsync).
2. **Cài + rollback**: `KINDLE_INSTALL_KEEP`, hard link `.prev`, nhánh `/tmp/titos_update` và
   `.update-pending` trong `titos.sh`, khôi phục `.deploy-items` khi khởi động. Thử bằng cách đặt
   tarball và `/tmp/titos_update` bằng tay qua SSH, trước khi có code tải.
3. **Tải + kiểm tra trong Titos**, nút *Check for updates* / *Update* trong Settings.
4. **Kiểm tra hằng ngày**, dấu trên Home, *Previous version* trong rescue screen.
5. (Sau, nếu cần) nhiều máy (§10), các app khác: cùng manifest, mỗi app một mục; hoặc một gói chung cho tất cả.

## 10. Nhiều máy (Oasis 3, Oasis 2, Paperwhite 12)

> Thiết kế chung với `titoetoet/titos`. Repo này chỉ phát hành gói của Voyage (`oasis2`), xem đầu file.

Phần update tự nó không phụ thuộc máy (curl, tar, sh, rename), chỉ cần mỗi máy nhận đúng gói:

- **Manifest theo nền tảng**: `latest.json` có `packages` thay cho một `url` duy nhất:
  ```json
  { "version": "0.4.0", "build": 1234, "notes": "…",
    "packages": {
      "oasis3": { "url": "titos-0.4.0-oasis3.tar.gz", "size": …, "sha256": "…", "minisig": "…" },
      "oasis2": { … },
      "pw12":   { … } } }
  ```
  Máy không có trong `packages` ⇒ "chưa có bản cho máy này", không tải gì.
- **Nhận diện máy**: mã thiết bị trong số serial (`/proc/usid`, như KOReader/FBInk), ghi trong
  binary thành tên nền tảng (`oasis3`…). Trusted comment của chữ ký thêm tên nền tảng: gói của máy
  này không cài được lên máy kia dù chữ ký thật.
- **Một gói chung nếu được**: nếu ba máy dùng cùng binary armhf (Titos tự nhận diện máy lúc chạy) thì
  chỉ cần một tarball, các mục trong `packages` trỏ cùng một file. Chỉ tách gói khi ABI khác (glibc
  của firmware, kiến trúc).
- Phần `.prev`/rollback, `/var/local`, `/mnt/us` giống nhau; chỉ cần đo lại chỗ trống và tmpfs
  trên từng máy (§5.3).

**Điều kiện trước**: Titos hiện **chỉ chạy trên Oasis 3**. `crates/graphics/src/device.rs` có một
`Model::KindleOasis3`; framebuffer là mxcfb (`crates/platform/src/kindle_fb`); pin/sạc đọc cứng
`max77796-*` (`crates/platform/src/battery/kindle.rs`, `system/scripts/usb-ssh.sh`); đèn vàng,
cảm biến sáng, con quay, nút lật trang được coi là luôn có. Hỗ trợ Oasis 2 và Paperwhite 12 là
việc port riêng (mỗi máy: framebuffer/kiểu refresh, cảm ứng, đèn, pin, nút, jailbreak cho firmware
của nó), làm trước hoặc song song, không phải một phần của auto update.

## 11. Câu hỏi còn mở

- Repo phát hành: repo này public, hay một repo public riêng chỉ chứa release, hay server riêng?
- `/var/tmp` (tmpfs) còn bao nhiêu khi Titos đang chạy: đủ giải nén 46 MB không (§5.3)?
- Định dạng version: semver tay + số commit, hay chỉ ngày (`2026.12.12`)?
- Có cần kênh beta ngay từ đầu không?
