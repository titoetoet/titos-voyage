# Bước 0 – Jailbreak Kindle Oasis 2 (9th gen, KOA2)

Tra cứu ngày 2026-12-11 từ dữ liệu KindleModding (`kindles.json`, `jailbreaks.json`) và các trang
hướng dẫn gốc (xem phần Nguồn). **Trước khi làm, mở lại trang gốc xem có gì thay đổi không.**

## Khác với Oasis 3 ở đâu (quan trọng)

| | Oasis 3 (tito) | Oasis 2 (bản này) |
|---|---|---|
| Firmware cuối | 5.18.2 | **5.16.2.1.1** (Amazon ngừng cập nhật dòng 9th gen từ 5.16.3) |
| ABI | hard-float (`ld-linux-armhf.so.3`) | **soft-float** (`ld-linux.so.3`) |
| Jailbreak | SpiderCat / Nosebleed | **WinterBreak2**, không được thì **WinterBreak** |
| Công cụ sau jailbreak | KPM + Jobman (`;kpm …`) | **KUAL + MRPI** (Jobman không hỗ trợ FW < 5.16.3) |
| SSH | Jobman (dropbear, 192.168.15.244) | **USBNetwork** (gói MRPI của NiLuJe, MobileRead), xem 0.5 |
| Đèn | trắng + ấm (lm3697) | **chỉ trắng** (`max77796-bl`) |

`$KINDLE` là thư mục Kindle được mount trên PC:
```bash
KINDLE=/run/media/cole/Kindle   # sửa lại cho đúng (lsblk -f)
```

---

## 0.1 Kiểm tra máy và firmware — **gửi lại cho mình kết quả**
- [ ] Bật **Airplane mode** ngay (tránh tự update, dù Oasis 2 không còn bản mới).
- [ ] ⋮ → Settings → Device Options → Device Info: ghi lại **firmware đầy đủ** (vd. `5.16.2.1.1`).
- [ ] Cùng trang: máy **Wi‑Fi** hay **Wi‑Fi + 3G/4G**? Bao nhiêu GB?
- [ ] Máy **đã đăng ký** tài khoản Amazon chưa? (WinterBreak cần đăng ký, WinterBreak2 thì không.)
- [ ] Máy có **quảng cáo** (Special Offers) không?

Firmware khác `5.16.2.1.1` (thấp hơn) thì báo mình: bảng phương pháp vẫn là WinterBreak2/WinterBreak
(cả hai hỗ trợ từ 5.6.1.1) nhưng cần kiểm tra lại.

## 0.2 Chuẩn bị
- [ ] Cắm USB, xóa mọi `update*.bin` / `update.bin.tmp.partial` ở thư mục gốc (nếu có).
- [ ] Backup toàn bộ ổ trước khi làm gì:
  ```bash
  B=backup/mnt-us-$(date +%F) && mkdir -p "$B" && rsync -rt --modify-window=2 "$KINDLE/" "$B/"
  ```

## 0.3a WinterBreak2 (thử trước, không cần đăng ký)
- [ ] Tải `https://github.com/KindleModding/Winterbreak2/releases/latest/download/wb2.zip`.
- [ ] Giải nén **trên PC**, chép sao cho thư mục `winterbreak2` nằm ngay gốc Kindle:
  ```bash
  unzip ~/Downloads/wb2.zip -d /tmp/wb2 && cp -r /tmp/wb2/winterbreak2 "$KINDLE/" && sync
  ```
  (Mở zip ra xem cấu trúc trước; nếu zip có thêm thư mục bọc ngoài thì chỉnh lệnh cho đúng.)
- [ ] Eject. Tắt Airplane mode, bật Wi‑Fi.
- [ ] Mở **Experimental Browser** (⋮ → Experimental Browser, hoặc Settings → Device Options → Advanced).
- [ ] Vào địa chỉ ghi trên trang hướng dẫn WinterBreak2 (lúc tra cứu là `https://penguins184.xyz/wb2`), bấm **Jailbreak**, chờ xong.
- Không chạy: kiểm tra lại vị trí thư mục `winterbreak2`, reboot, thử lại.
  Theo trang gốc: FW < 5.16.4 mà WinterBreak2 không được thì dùng **WinterBreak** (0.3b).

## 0.3b WinterBreak (nếu 0.3a hỏng; cần máy đã đăng ký Amazon)
- [ ] Bật **Airplane mode** rồi **reboot**.
- [ ] Tải `https://github.com/KindleModding/WinterBreak/releases/latest/download/WinterBreak.tar.gz`,
      giải nén **trên PC** rồi chép đè lên Kindle. Trên Linux phải chép cả **thư mục ẩn**
      `.active_content_sandbox`:
  ```bash
  mkdir -p /tmp/wb && tar xzf ~/Downloads/WinterBreak.tar.gz -C /tmp/wb && cp -a /tmp/wb/. "$KINDLE/" && sync
  ls -a "$KINDLE" | grep active_content   # phải thấy .active_content_sandbox
  ```
- [ ] Eject. Mở **Kindle Store** (biểu tượng giỏ hàng), trả lời **Yes** khi hỏi tắt Airplane mode.
- [ ] Trong Mesquito, bấm biểu tượng **WinterBreak**. Sau ~30 giây máy in chữ lên màn hình rồi khởi động lại giao diện = thành công.
- Lỗi "Unexpected error" hoặc chỉ hiện trang Store: xem mục Troubleshooting của trang gốc (thay cache LocalStorage hoặc reset).

## 0.4 Sau jailbreak (đã làm 2026-12-11 bằng WinterBreak2, jb.sh v2.6.0)
- Kết quả: `documents/JAILBROKEN.txt` ("You are jailbroken!"), `libkh/bin/fbink`, firmware 5.16.2.1.1.
- jb.sh bản mới **tự chặn OTA, tự cài KPM** (gói dựng cho cả kindlepw2 = soft-float). Không cần hotfix/renameotabin.
- **KUAL/MRPI: bỏ.** kindlemodding.org ghi KUAL "obsolete and does not work" với jailbreak kiểu mới (hdnext).
  Thay vào đó dùng **scriptlet**: file `.sh` có header `# Name:` đặt trong `documents/`, hiện như một cuốn sách, bấm là chạy.
- **Jobman không hỗ trợ FW < 5.16.3** → KOA2 không có SSH của Jobman; repo KPM chỉ có gói kindlehf.
- Probe: `tito-koa2/probe.sh` + scriptlet `documents/koa2-probe.sh` (nguồn: `system/scriptlets/`).
  Bấm "KOA2 Probe (Tito)" trong thư viện → ra `koa2-probe.txt` ở gốc ổ USB.
- [ ] Xóa file `update*.bin` / `update.bin.tmp.partial` ở gốc ổ nếu có (2026-12-11: không có).

## 0.5 SSH (đã làm 2026-12-11)
Firmware có `/etc/upstart/sshd.conf` nhưng thiếu `/usr/local/sbin/dropbear`; Jobman không hỗ trợ FW < 5.16.3.
Nên tự build dropbear của Jobman (cùng commit + `dropbear.patch`) và `sftp-server`, tĩnh musl, soft-float:

- `mise run koa2:dropbear` → `thirdparty/koa2-ssh/{dropbearmulti,sftp-server}` (deploy/build-dropbear-koa2.sh).
- Bố cục như Jobman để `system/scripts/usb-ssh.sh` dùng nguyên: `/mnt/us/jobman/bin/{dropbearmulti,sftp-server}`,
  `/mnt/us/jobman/ssh/etc/dropbear/authorized_keys` (= `~/.ssh/kindle_ed25519.pub`), `/mnt/us/jobman/ssh/etc/config.toml`
  (`PORT = 22`, `KINDLE_IP = "192.168.15.244"`, `ALLOW_PASSWORD_LOGIN = false`).
- Lần đầu (chưa có Tito): scriptlet **"Tito SSH Wi-Fi (KOA2)"** (`documents/koa2-ssh-wifi.sh` → `/mnt/us/tito-koa2/ssh-wifi.sh`)
  chạy dropbear key-only trên Wi‑Fi port 22 và hiện IP. Khi Tito chạy: Tools → **SSH Wi-Fi** / **SSH USB**.
- PC: alias `koa2` trong `~/.ssh/config`, **không** phải `kindle` (alias đó là Oasis 3):
  ```
  Host koa2
    HostName koa2
    HostKeyAlias koa2
    ProxyCommand env KINDLE_ALIAS=koa2 ~/Projects/kindle2-oasis/deploy/kindle-connect.sh %p
    User root
    IdentityFile ~/.ssh/kindle_ed25519
  ```
  `kindle-connect.sh` dò máy qua USB rồi Wi‑Fi, nhận ra máy bằng host key của alias.

## Xong bước 0 (2026-12-11)
- Jailbreak WinterBreak2, OTA bị chặn, scriptlet chạy được.
- SSH vào được máy qua Wi‑Fi (`ssh koa2`), scp/sftp chạy.

## Nguồn
- Dữ liệu Wizard: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/static/kindles.json, `.../static/jailbreaks.json`
- WinterBreak2: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/WinterBreak2/__index.md
- WinterBreak: https://raw.githubusercontent.com/KindleModding/kindlemodding.github.io/main/content/jailbreaking/WinterBreak/__index.md
- KUAL/MRPI: `.../content/jailbreaking/Legacy/post-jailbreak/installing-kual-mrpi/__index.md`
- Chặn OTA kiểu cũ: `.../content/jailbreaking/Legacy/post-jailbreak/disable-ota.md`
- Jobman không hỗ trợ FW < 5.16.3: `.../content/jailbreaking/whats-next/jailbreaking-manager/__index.md`
- Hard-float từ 5.16.3: `.../content/jailbreaking/Legacy/jailbreak-faq.md`, `.../content/kindle-dev/kindle-sdk.md`
- KOReader `frontend/device/kindle/device.lua` (KindleOasis2), FBInk `fbink_device_id.c` (Oasis 2 "Cognac", Zelda).
