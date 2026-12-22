#!/bin/sh
# store.sh – Titos trên Kindle Voyage, trong một ảnh ext3 trên /mnt/us.
#
# /var/local của Voyage chỉ có 63 MB (còn ~20 MB trống), Titos cần ~57 MB và gấp đôi khi cập nhật.
# Nên Titos và các app nằm trong /mnt/us/titos-voyage/titos.ext3 (ext3, loop), mount ở
# /var/local/titos-store; /var/local/<app> là symlink vào đó, nên mọi đường dẫn ghi cứng
# /var/local/titos, /var/local/notes… của Titos vẫn đúng.
#
#   store.sh create MB   tạo ảnh (chỉ khi chưa có)
#   store.sh mount [S]   mount (fsck trước nếu cần) và đặt symlink; đã mount thì thôi.
#                        S: chờ tối đa S giây nếu /mnt/us đang ở chế độ USB drive
#   store.sh umount      gỡ ra (Titos phải đang tắt): để chế độ USB drive dùng được
#   store.sh hook        (cài và mỗi bản cập nhật, scripts/kindle-setup.sh) chép store.sh này vào
#                        /mnt/us/titos-voyage và đặt khối "titos-voyage store" vào /mnt/us/emergency.sh
#                        (từ emergency.sh cạnh script): mount ảnh lúc khởi động
#   store.sh remove      (installer.sh purge) bỏ hẳn: chỉ khi trong ảnh không còn file nào
#   store.sh status
#
# Ảnh mở từ /mnt/base-us (vfat), không qua lớp FUSE /mnt/us.
#
# Chế độ USB drive: volumd gỡ /mnt/base-us kiểu "lazy" rồi đưa cả phân vùng FAT cho máy tính, kể cả
# khi ảnh đang mount (đo 2026-12-21: 70 giây Kindle và máy tính cùng giữ một FAT). Nên lúc ảnh
# mount, cáp USB phải là mạng USB (useUsbForNetwork 1: chỉ sạc, SSH qua 192.168.15.244), không bao
# giờ là ổ đĩa. volumd chỉ đổi gadget (g_file_storage <-> g_ether) lúc rút cáp: cáp đang ngoài thì
# gửi một usbPlugOut giả để nó đổi ngay. `umount` trả cáp về ổ đĩa cho lần cắm sau.
# usb-ssh.sh (Titos) cũng từ chối chế độ drive lúc một file trên /mnt/us đang mount (pinned).

# TITOS_*: tools/test-installer.sh chuyển các đường dẫn đi chỗ khác, và thay mount, umount…
export PATH="${TITOS_STORE_BIN:+$TITOS_STORE_BIN:}/usr/bin:/bin:/usr/sbin:/sbin:$PATH"
LOCAL=${TITOS_LOCAL:-/var/local}
US=${TITOS_USERSTORE:-/mnt/us}
IMG=${TITOS_BASE_US:-/mnt/base-us}/titos-voyage/titos.ext3
MP=$LOCAL/titos-store
EMERGENCY=${TITOS_EMERGENCY:-$US/emergency.sh}
# /var/local (ext3): log ghi qua /mnt/us (FUSE) mất khi máy tự khởi động lại.
LOG=$LOCAL/titos-store.log
APPS="titos notes calendar settings calculator sudoku file-manager flashcards wifi-transfer audiobooks .titos-install"

log() { echo "$(date '+%F %T') $*" >> "$LOG"; }

# Cáp đang cắm: bộ sạc MAX77696 của Voyage, `present` (`online` vẫn là 1 sau khi rút cáp).
cable_in() {
	[ "$(cat /sys/class/power_supply/max77696-charger/present 2> /dev/null)" = 1 ]
}

# $1 = 1: cáp là mạng USB (ảnh đang mount); 0: ổ đĩa như mặc định của Amazon.
usb_mode() {
	if [ "$(lipc-get-prop com.lab126.volumd useUsbForNetwork 2> /dev/null)" != "$1" ]; then
		lipc-set-prop -i com.lab126.volumd useUsbForNetwork "$1" 2>> "$LOG"
		log "useUsbForNetwork $1"
	fi
	[ "$1" = 1 ] || return 0
	grep -q '^g_file_storage ' /proc/modules || return 0
	if cable_in; then
		# Cắm sẵn mà vẫn là gadget ổ đĩa: volumd đổi khi rút cáp ra.
		log "cable in with the Mass Storage gadget: USB networking from the next plug"
		return 0
	fi
	lipc-send-event com.lab126.hal usbUnconfigured 2>> "$LOG"
	lipc-send-event com.lab126.hal usbPlugOut 2>> "$LOG"
	i=0
	while grep -q '^g_file_storage ' /proc/modules && [ $i -lt 10 ]; do sleep 1; i=$((i + 1)); done
	log "gadgets now: $(sed -n 's/^\(g_[a-z_]*\) .*/\1/p' /proc/modules | tr '\n' ' ')"
}

links() {
	for a in $APPS; do
		if [ -L "$LOCAL/$a" ]; then
			[ "$(readlink "$LOCAL/$a")" = "titos-store/$a" ] || ln -sfn "titos-store/$a" "$LOCAL/$a"
		elif [ -e "$LOCAL/$a" ]; then
			log "$LOCAL/$a is a real folder, left as it is"
		else
			ln -s "titos-store/$a" "$LOCAL/$a"
		fi
	done
}

# emergency.sh không có khối của store, ra stdout.
without_block() {
	awk '/^# >>> titos-voyage store/ { skip = 1 } !skip { print } /^# <<< titos-voyage store/ { skip = 0 }' "$EMERGENCY"
}

# Thay một lần: KMC có thể đọc file này bất cứ lúc nào. Không đổi gì thì không ghi.
write_emergency() {
	cat > "$EMERGENCY.new" || { rm -f "$EMERGENCY.new"; return 1; }
	if cmp -s "$EMERGENCY.new" "$EMERGENCY"; then rm -f "$EMERGENCY.new"; else mv -f "$EMERGENCY.new" "$EMERGENCY"; fi
}

hook() {
	here=$(cd "$(dirname "$0")" && pwd)
	block=$(sed -n '/^# >>> titos-voyage store/,/^# <<< titos-voyage store/p' "$here/emergency.sh" 2> /dev/null)
	[ -n "$block" ] || { echo "No store block in $here/emergency.sh" >&2; return 1; }
	dir=$US/titos-voyage
	if ! cmp -s "$here/store.sh" "$dir/store.sh"; then
		mkdir -p "$dir" && cp "$here/store.sh" "$dir/store.sh.new" && mv -f "$dir/store.sh.new" "$dir/store.sh" || return 1
	fi
	# Đã có khối: thay tại chỗ. Chưa có: ngay sau shebang, trước mọi `exit` của người khác.
	if [ ! -f "$EMERGENCY" ]; then
		printf '#!/bin/sh\n%s\n' "$block" | write_emergency
	elif grep -q '^# >>> titos-voyage store' "$EMERGENCY" && grep -q '^# <<< titos-voyage store' "$EMERGENCY"; then
		{ sed '/^# >>> titos-voyage store/,$d' "$EMERGENCY"; printf '%s\n' "$block"
			sed '1,/^# <<< titos-voyage store/d' "$EMERGENCY"; } | write_emergency
	elif head -n 1 "$EMERGENCY" | grep -q '^#!'; then
		{ head -n 1 "$EMERGENCY"; printf '%s\n' "$block"; tail -n +2 "$EMERGENCY"; } | write_emergency
	else
		{ printf '%s\n' "$block"; cat "$EMERGENCY"; } | write_emergency
	fi || return 1
	sync
}

# Chỉ xoá ảnh khi đang mount (thấy được bên trong) và không còn file nào của ai.
remove() {
	mountpoint -q "$MP" || { echo "The store isn't mounted: left as it is"; return 1; }
	left=$(find "$MP/" ! -type d | head -n 1)
	[ -z "$left" ] || { echo "The store isn't empty ($left): left as it is"; return 1; }
	sh "$0" umount || return 1
	rm -f "$IMG"
	rm -f "$US/titos-voyage/store.sh"
	rmdir "$US/titos-voyage" 2> /dev/null
	if [ -f "$EMERGENCY" ]; then
		without_block | write_emergency
		grep -qv -e '^#!' -e '^[[:space:]]*$' "$EMERGENCY" || rm -f "$EMERGENCY"
	fi
	for a in $APPS; do
		[ -L "$LOCAL/$a" ] && [ "$(readlink "$LOCAL/$a")" = "titos-store/$a" ] && rm -f "$LOCAL/$a"
	done
	rmdir "$MP" 2> /dev/null
	rm -f "$LOCAL/titos-store.sh" "$LOG"
	sync
	return 0
}

case $1 in
	hook) hook ;;
	remove) remove ;;
	create)
		[ -e "$IMG" ] && { echo "$IMG already exists"; exit 1; }
		mb=${2:-320}
		mkdir -p "${IMG%/*}"
		# Hỏng (hết chỗ…): không để lại file dở. Có $IMG là có một ảnh đã xong.
		dd if=/dev/zero of="$IMG.part" bs=1048576 count="$mb" 2>> "$LOG" &&
			mke2fs -q -F -j -L titos -m 0 "$IMG.part" >> "$LOG" 2>&1 &&
			sync && mv "$IMG.part" "$IMG" || { log "create failed"; rm -f "$IMG.part"; exit 1; }
		sync
		log "created $IMG ($mb MB)"
		;;
	mount)
		if mountpoint -q "$MP"; then links; usb_mode 1; exit 0; fi
		# Khởi động lúc đang cắm cáp: volumd vào chế độ USB drive trước (/mnt/base-us đã gỡ, ảnh
		# không thấy). Chờ máy tính eject (tối đa $2 giây, mặc định 0: không chờ).
		i=0
		while [ ! -f "$IMG" ] && [ $i -lt "${2:-0}" ]; do
			[ $i = 0 ] && log "waiting for the userstore (drive mode $(lipc-get-prop com.lab126.volumd driveModeState 2> /dev/null))"
			sleep 5; i=$((i + 5))
		done
		[ -f "$IMG" ] || { log "no $IMG"; exit 1; }
		mkdir -p "$MP"
		# Journal replays on mount; a real error (exit ≥ 4) leaves it unmounted, Amazon UI stays.
		# Một lần kiểm tra toàn bộ khi có dấu (sau một lần nghi hỏng, như USB drive lúc ảnh mount).
		if [ -e "$MP.force-fsck" ]; then
			log "forced e2fsck"
			e2fsck -fy "$IMG" >> "$LOG" 2>&1
			rm -f "$MP.force-fsck"
		fi
		e2fsck -p "$IMG" >> "$LOG" 2>&1
		rc=$?
		[ $rc -ge 4 ] && { log "e2fsck failed ($rc): not mounted"; exit 1; }
		# data=ordered: không để khối dữ liệu cũ lẫn vào file mới sau một lần mất điện.
		mount -t ext3 -o loop,noatime,data=ordered "$IMG" "$MP" 2>> "$LOG" || { log "mount failed"; exit 1; }
		links
		log "mounted"
		usb_mode 1
		;;
	umount)
		mountpoint -q "$MP" || exit 0
		if pidof titos > /dev/null 2>&1; then echo "Titos is running"; exit 1; fi
		sync
		umount "$MP" 2>> "$LOG" || { log "umount failed (busy)"; exit 1; }
		log "unmounted"
		usb_mode 0
		;;
	status)
		mountpoint -q "$MP" && echo mounted || echo "not mounted"
		df -k "$MP" 2> /dev/null | tail -n 1
		;;
	*) echo "Usage: $0 create [MB] | mount | umount | hook | remove | status" >&2; exit 2 ;;
esac
