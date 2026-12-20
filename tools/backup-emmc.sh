#!/bin/sh
# backup-emmc.sh – sao lưu eMMC của Kindle về PC qua SSH, CHỈ ĐỌC (dd từ máy, không ghi gì lên máy
# ngoài một lệnh `sync`). Làm NGAY sau khi jailbreak một máy mới, trước khi cài Titos.
#
#   tools/backup-emmc.sh [host]          # mặc định host = $KINDLE_HOST hoặc "kindle"
#   tools/backup-emmc.sh [host] --all    # cả các phân vùng lớn (userstore /mnt/us: vài GB)
#
# Vì sao (docs/pw12/PORT.md §8): Kindle MediaTek (Paperwhite 5/11/12, Scribe…) không có đường cứu bằng
# phần mềm khi đã không boot được: fastboot khoá, không có BootROM mở (mtkclient), UART chỉ xem log.
# Còn lại là tháo eMMC ra ghi trực tiếp, và lúc đó cần bản gốc của CHÍNH máy đó (các phân vùng có
# dữ liệu riêng của máy: serial, khoá, calibration màn hình).
#
# Lấy về backup/<thời điểm>/ (đã gitignore):
#   layout.txt        mỗi phân vùng: tên thiết bị, PARTNAME, sector bắt đầu, số sector, đang mount ở đâu
#   gpt-head.bin      34 sector đầu của đĩa (MBR bảo vệ + bảng GPT chính)
#   <tên>.img.gz      nội dung phân vùng (gzip -1 trên máy: phần trống nén gần hết)
#   SHA256SUMS        sha256 của nội dung GỐC (chưa nén) đọc trên máy; script kiểm lại sau khi tải
#   info.txt          firmware, /proc/mounts, /proc/partitions, /proc/cmdline
# Phân vùng lớn hơn 1 GiB (userstore) bị bỏ qua nếu không có --all: sách thì chép qua USB là được.
# Phân vùng đang mount ghi được (/var/local) có thể chụp không hoàn toàn nhất quán: đủ để cứu máy,
# rootfs và boot thì mount read-only nên chụp chuẩn. rpmb không đọc được bằng dd, bỏ qua.
#
# Bản sao lưu có serial và khoá riêng của máy: đừng chia sẻ, giữ ở nơi an toàn (ngoài PC này nữa).
set -eu

HOST=${1:-${KINDLE_HOST:-kindle}}
ALL=${2:-}
MAX_KB=$((1024 * 1024))
OUT="$(dirname "$0")/../backup/$(date -u '+%Y%m%dT%H%M%SZ')"

CTL="${XDG_RUNTIME_DIR:-/tmp}/backup-emmc-$$.sock"
REMOTE_PATH='export PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin:$PATH;'
r() {
	ssh -S "$CTL" "$HOST" "$REMOTE_PATH $1"
}

echo "Kết nối tới $HOST…"
ssh -f -N -M -S "$CTL" -o ControlPersist=3600 -o ConnectTimeout=5 "$HOST" || {
	echo "Không SSH được vào $HOST." >&2
	exit 1
}
trap 'ssh -S "$CTL" -O exit "$HOST" 2> /dev/null' EXIT
mkdir -p "$OUT"

{
	echo "# $(date -u '+%Y-%m-%d %H:%M:%S UTC') từ $HOST"
	r 'cat /etc/prettyversion.txt 2> /dev/null; echo; echo "## /proc/cmdline"; cat /proc/cmdline; echo "## /proc/partitions"; cat /proc/partitions; echo "## /proc/mounts"; cat /proc/mounts'
} > "$OUT/info.txt"

# Các phân vùng eMMC (mmcblk0p*, mmcblk0boot0/1), không rpmb: "tên kích_thước_KB".
PARTS=$(r "awk '\$4 ~ /^mmcblk[0-9]+(p[0-9]+|boot[0-9]+)\$/ { print \$4, \$3 }' /proc/partitions")
[ -n "$PARTS" ] || { echo "Không thấy phân vùng mmcblk nào trên $HOST." >&2; exit 1; }
DISK=$(echo "$PARTS" | head -n 1 | sed 's/^\(mmcblk[0-9]*\).*/\1/')

{
	printf '%-16s %-14s %12s %12s  %s\n' "thiết bị" PARTNAME start size mount
	# shellcheck disable=SC2016 # chạy trên máy
	r 'for p in /sys/block/'"$DISK"'/'"$DISK"'*; do
		n=${p##*/}
		case $n in *rpmb) continue ;; esac
		name=$(sed -n "s/^PARTNAME=//p" "$p/uevent" 2> /dev/null)
		m=$(awk -v d="/dev/$n" "\$1 == d { print \$2 }" /proc/mounts | tr "\n" " ")
		printf "%-16s %-14s %12s %12s  %s\n" "$n" "${name:--}" "$(cat "$p/start" 2> /dev/null || echo -)" "$(cat "$p/size")" "$m"
	done'
} > "$OUT/layout.txt"
cat "$OUT/layout.txt"

r "dd if=/dev/$DISK bs=512 count=34 2> /dev/null" > "$OUT/gpt-head.bin"

# Ghi hết những gì đang trong bộ nhớ xuống trước (/var/local).
r sync

: > "$OUT/SHA256SUMS"
echo "$PARTS" | while read -r name kb; do
	if [ "$kb" -gt "$MAX_KB" ] && [ "$ALL" != --all ]; then
		echo "Bỏ qua $name ($((kb / 1024)) MB, thêm --all để lấy)."
		continue
	fi
	echo "$name ($((kb / 1024)) MB)…"
	sum=$(r "dd if=/dev/$name bs=1M 2> /dev/null | sha256sum" < /dev/null | cut -d ' ' -f 1)
	r "dd if=/dev/$name bs=1M 2> /dev/null | gzip -1" < /dev/null > "$OUT/$name.img.gz"
	got=$(gzip -dc "$OUT/$name.img.gz" | sha256sum | cut -d ' ' -f 1)
	if [ "$sum" = "$got" ]; then
		echo "$sum  $name.img" >> "$OUT/SHA256SUMS"
	else
		echo "SAI: $name tải về không khớp sha256 đọc trên máy ($got, máy: $sum). Chạy lại." >&2
		echo "$sum  $name.img  # KHÔNG KHỚP" >> "$OUT/SHA256SUMS"
	fi
done

echo
echo "Xong: $OUT"
grep -q "KHÔNG KHỚP" "$OUT/SHA256SUMS" && { echo "Có phân vùng không khớp: xem SHA256SUMS." >&2; exit 1; }
echo "Chép thư mục này ra một chỗ khác nữa (ổ ngoài, cloud riêng): nó chỉ dùng được cho đúng máy này."
