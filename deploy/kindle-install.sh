#!/bin/sh
# Cài bản mới của một app vào thư mục của nó trên Kindle (/var/local/<app>), từ tar ở stdin.
# Các task *:deploy chép script này sang /var/tmp rồi gọi:
#   tar -C dist -cf - . | ssh kindle sh /var/tmp/kindle-install.sh THƯ_MỤC TÊN_PROCESS [THƯ_MỤC_GỘP...]
#
# Không bao giờ để lại bản cài trộn hai phiên bản, hay thiếu binary/font/thư viện:
# 1. Khóa (flock): hai deploy cùng lúc thì cái sau dừng ngay.
# 2. Giải nén vào /var/tmp (tmpfs), kiểm tra /var/local còn đủ chỗ cho cả bản mới bên cạnh bản cũ.
# 3. Chép bản mới vào THƯ_MỤC/.deploy-new trong lúc app VẪN CHẠY bản cũ. Hỏng ở đây (hết chỗ,
#    mất kết nối) thì bản đang cài chưa bị đụng tới.
# 4. Dừng app (kill TÊN_PROCESS, chờ thoát; /tmp/<process>_deploy báo launcher đây là deploy:
#    titos.sh khi đó không bật lại UI Amazon).
# 5. Chỉ còn đổi tên trên cùng phân vùng: mục cũ sang .deploy-old, mục mới vào chỗ. Lỗi thì
#    trả lại mục cũ; bị ngắt hẳn thì lần deploy sau khôi phục mục cũ còn thiếu (.deploy-items).
#
# Bản cập nhật (system/titos.sh, docs/titos/UPDATE.md §5) đặt thêm:
#   KINDLE_INSTALL_STAGE=THƯ_MỤC  giải nén ngay trong THƯ_MỤC/.deploy-stage (cùng phân vùng: đổi tên,
#                                 không chép; tmpfs /var chỉ ~55 MB, không đủ cho bản Titos ~46 MB)
#   KINDLE_INSTALL_NEED=KB        kích thước bản mới khi giải nén: thiếu chỗ thì dừng trước khi giải
#                                 nén (tar đầy phân vùng thì app khác cũng hết chỗ ghi)
#   KINDLE_INSTALL_KEEP=.prev     giữ các mục cũ trong THƯ_MỤC/.prev (file giống hệt bản mới thì
#                                 hard link sang bản mới, không tốn chỗ), kèm .prev/.items cho
#                                 scripts/rollback.sh trả lại bản cũ.
#   KINDLE_INSTALL_FROM=THƯ_MỤC   bản mới đã giải nén sẵn ở THƯ_MỤC (cùng phân vùng, bị chuyển đi):
#                                 không đọc stdin (scripts/install-update.sh, gói nhiều app)
#
# Kindle Voyage: /var/local chỉ ~60 MB, không chứa nổi Titos (~57 MB). Phần nặng nằm ở "kho" trên
# /mnt/us ($STORE, mặc định /mnt/us/.titos-store, FAT): mỗi lần cài giải nén vào $STORE/<id>/, còn
# thư mục của app trên /var/local giữ nguyên hình dạng, trong đó tệp lớn (>= $BIG_KB KB) là symlink
# sang kho, tệp nhỏ và tệp phải dùng được khi /mnt/us đang xuất ra PC (script, thư viện, titos-rescue)
# là bản chép thật. Đổi tên, .prev, rollback.sh làm việc trên symlink như trên tệp thật. Kho nào
# không còn symlink nào trỏ tới thì bị xóa (store_gc). KINDLE_INSTALL_STORE= (rỗng): không dùng kho.
#   sh kindle-install.sh --unpack GÓI.tar.gz THƯ_MỤC [KB]
#                                 giải nén một bản phát hành (titos/ và mỗi app một thư mục) vào
#                                 THƯ_MỤC (trên /var/local), sẵn cho KINDLE_INSTALL_FROM. Tệp trùng
#                                 nhau là hard link trong gói; FAT không có hard link, nên kho giữ mỗi
#                                 tệp một lần và danh sách titos/scripts/package.list (titos-release.sh)
#                                 nói tệp nào trùng tệp nào.
#   sh kindle-install.sh --gc     xóa các kho không còn dùng.
#   KINDLE_INSTALL_ROOT=THƯ_MỤC   nơi chứa các thư mục app (mặc định /var/local): store_gc tìm symlink ở đó.
#
# Mục không có trong bản mới (titos.toml, Settings.toml.old, data/, info.log…) không bị đụng tới. THƯ_MỤC_GỘP
# (vd. apps của Titos) được gộp từng tệp thay vì thay cả thư mục: tệp các deploy khác thêm vào vẫn còn.
set -e

STORE=${KINDLE_INSTALL_STORE-/mnt/us/.titos-store}
LOCAL_ROOT=${KINDLE_INSTALL_ROOT:-/var/local}
BIG_KB=${KINDLE_INSTALL_BIG_KB:-64}
# Chừa thêm chỗ ngoài kích thước bản mới (KB): log, cache của các app đang chạy.
MARGIN=${KINDLE_INSTALL_MARGIN:-4096}

# Xóa các kho không còn symlink nào dưới $LOCAL_ROOT trỏ tới ($1: một kho đang dựng, giữ lại).
# Không liệt kê được symlink thì không xóa gì.
store_gc() {
	[ -n "$STORE" ] && [ -d "$STORE" ] || return 0
	used=/tmp/kindle-store-used.$$
	if ! find "$LOCAL_ROOT" -type l > "$used.links" 2> /dev/null; then
		rm -f "$used.links"
		return 0
	fi
	while read -r l; do
		t=$(readlink "$l" 2> /dev/null) || continue
		case $t in "$STORE"/*) t=${t#"$STORE"/}; echo "${t%%/*}" ;; esac
	done < "$used.links" | sort -u > "$used"
	for d in "$STORE"/*; do
		[ -d "$d" ] || continue
		[ "${d##*/}" = "${1:-}" ] && continue
		grep -qx "${d##*/}" "$used" || rm -rf "$d"
	done
	rm -f "$used" "$used.links"
}

# Tệp phải nằm trên /var/local dù lớn: dùng khi /mnt/us đang ở PC, hoặc khi cứu hộ.
store_local() {
	case /$1 in
		*.sh | */scripts/* | */libs/* | */titos-rescue | */VERSION) return 0 ;;
	esac
	return 1
}

# Dựng $2 (trên /var/local) theo hình của kho $1: thư mục thật, tệp lớn là symlink sang kho, tệp
# còn lại chép sang. Thiếu chỗ cho phần chép thì dừng trước khi chép.
store_farm() {
	src=$1
	dst=$2
	tmp=/tmp/kindle-store-farm.$$
	mkdir -p "$dst"
	(cd "$src" && find . -type d) > "$tmp.dirs"
	while read -r d; do mkdir -p "$dst/$d"; done < "$tmp.dirs"
	(cd "$src" && du -ak .) > "$tmp.du"
	need=0
	while IFS='	' read -r kb p; do
		[ -f "$src/$p" ] || continue
		if [ "$kb" -lt "$BIG_KB" ] || store_local "${p#./}"; then need=$((need + kb + 4)); fi
	done < "$tmp.du"
	free=$(df -kP "$dst" | awk 'NR == 2 { print $4 }')
	if [ $((need + MARGIN)) -gt "$free" ]; then
		echo "Không đủ chỗ trên $(df -kP "$dst" | awk 'NR == 2 { print $6 }'): phần nằm ngoài kho cần ${need} KB (+${MARGIN} KB dự phòng), còn ${free} KB." >&2
		rm -f "$tmp.dirs" "$tmp.du"
		return 1
	fi
	while IFS='	' read -r kb p; do
		[ -f "$src/$p" ] || continue
		p=${p#./}
		if [ "$kb" -lt "$BIG_KB" ] || store_local "$p"; then
			cp "$src/$p" "$dst/$p"
			# FAT không giữ quyền: chạy được ở kho thì chạy được ở đây.
			if [ -x "$src/$p" ]; then chmod 755 "$dst/$p"; else chmod 644 "$dst/$p"; fi
		else
			ln -s "$src/$p" "$dst/$p"
		fi
	done < "$tmp.du"
	rm -f "$tmp.dirs" "$tmp.du"
}

store_id() {
	echo "$1-$(date +%s)-$$"
}

if [ "$1" = --gc ]; then
	store_gc
	exit 0
fi

if [ "$1" = --unpack ]; then
	PKG=$2
	OUT=$3
	UNPACKED=${4:-0}
	[ -f "$PKG" ] && [ -n "$OUT" ] || { echo "Dùng: $0 --unpack GÓI THƯ_MỤC [KB]" >&2; exit 2; }
	rm -rf "$OUT"
	if [ -z "$STORE" ]; then
		mkdir -p "$OUT"
		gzip -dc "$PKG" | tar -C "$OUT" -xf -
		exit 0
	fi
	mkdir -p "$STORE"
	store_gc
	free=$(df -kP "$STORE" | awk 'NR == 2 { print $4 }')
	if [ $((UNPACKED + MARGIN)) -gt "$free" ]; then
		echo "Không đủ chỗ trên $(df -kP "$STORE" | awk 'NR == 2 { print $6 }'): bản mới cần ${UNPACKED} KB (+${MARGIN} KB dự phòng), còn ${free} KB." >&2
		exit 1
	fi
	SRC=$STORE/$(store_id pkg)
	trap 'rm -rf "$SRC" "$OUT"' EXIT
	mkdir -p "$SRC"
	# Trên FAT các hard link của gói không tạo được: tar báo lỗi từng cái rồi đi tiếp. Gói đủ hay
	# không là do package.list nói (số tệp, số byte), không phải mã thoát của tar.
	gzip -dc "$PKG" | tar -C "$SRC" -xf - 2> /tmp/kindle-store-tar.$$ || true
	LIST=$SRC/titos/scripts/package.list
	if ! [ -f "$LIST" ]; then
		cat /tmp/kindle-store-tar.$$ >&2 2> /dev/null
		rm -f /tmp/kindle-store-tar.$$
		echo "Gói không có titos/scripts/package.list: không cài được vào kho." >&2
		exit 1
	fi
	# Kho giữ mỗi tệp một lần, cả trên hệ tệp có hard link.
	while IFS='	' read -r kind a b; do
		[ "$kind" = link ] && rm -f "$SRC/$a"
	done < "$LIST"
	files=$(sed -n 's/^files	//p' "$LIST")
	bytes=$(sed -n 's/^bytes	//p' "$LIST")
	got_files=$(find "$SRC" -type f | wc -l)
	got_bytes=$(ls -lR "$SRC" | awk '/^-/ { s += $5 } END { printf "%d\n", s }')
	if [ "$got_files" -ne "$files" ] || [ "$got_bytes" -ne "$bytes" ]; then
		cat /tmp/kindle-store-tar.$$ >&2 2> /dev/null
		rm -f /tmp/kindle-store-tar.$$
		echo "Giải nén không đủ: $got_files tệp, $got_bytes byte; gói có $files tệp, $bytes byte." >&2
		exit 1
	fi
	rm -f /tmp/kindle-store-tar.$$
	store_farm "$SRC" "$OUT"
	# Tệp trùng: cùng symlink, hoặc hard link tới bản chép.
	while IFS='	' read -r kind a b; do
		[ "$kind" = link ] || continue
		case "$a$b" in /* | *..*) echo "package.list: $a" >&2; exit 1 ;; esac
		mkdir -p "$(dirname "$OUT/$a")"
		if [ -L "$OUT/$b" ]; then
			ln -s "$(readlink "$OUT/$b")" "$OUT/$a"
		else
			ln "$OUT/$b" "$OUT/$a"
		fi
	done < "$LIST"
	sync
	trap - EXIT
	exit 0
fi

APP=$1
PROC=$2
[ -n "$APP" ] && [ -n "$PROC" ] || { echo "Dùng: $0 THƯ_MỤC TÊN_PROCESS [THƯ_MỤC_GỘP...]" >&2; exit 2; }
shift 2
MERGE=" $* "
NAME=${APP##*/}
STAGE=${KINDLE_INSTALL_STAGE:-/var/tmp}/$NAME.new
# Giải nén trên chính phân vùng của app: bản mới đã chiếm chỗ khi giải nén xong.
[ "${KINDLE_INSTALL_STAGE:-}" = "$APP" ] && STAGE=$APP/.deploy-stage
FROM=${KINDLE_INSTALL_FROM:-}
[ -n "$FROM" ] && STAGE=$FROM
STAGE_FS=${STAGE%/*}
KEEP=${KINDLE_INSTALL_KEEP:+$APP/$KINDLE_INSTALL_KEEP}
NEW=$APP/.deploy-new
OLD=$APP/.deploy-old
ITEMS=$APP/.deploy-items
exec 9> /tmp/kindle-deploy.lock
flock -n 9 || { echo "Đang có một deploy khác chạy trên Kindle: thử lại sau." >&2; exit 1; }

mkdir -p "$APP"
# Lần trước bị ngắt giữa lúc đổi tên: trả lại các mục cũ còn thiếu.
if [ -f "$ITEMS" ]; then
	while read -r p; do
		[ -n "$p" ] && [ -e "$OLD/$p" ] && ! [ -e "$APP/$p" ] && mv "$OLD/$p" "$APP/$p" &&
			echo "Khôi phục $p từ lần deploy bị ngắt trước."
	done < "$ITEMS"
	rm -f "$ITEMS"
fi
# Bản tạm cũ (cả chỗ cũ $APP.new trên /var/local) chiếm chỗ: xóa.
[ -n "$FROM" ] || rm -rf "$STAGE"
rm -rf "$NEW" "$OLD" "$APP.new"
# Bản cũ giữ lại lần trước: bản đang chạy đã được dùng, chỗ cần cho bản mới.
[ -n "$KEEP" ] && rm -rf "$KEEP"
SRC=
trap 'rm -rf "$STAGE" "$NEW"; [ -n "$SRC" ] && store_gc' EXIT

if [ -n "${KINDLE_INSTALL_NEED:-}" ]; then
	free=$(df -kP "$STAGE_FS" | awk 'NR == 2 { print $4 }')
	if [ $((KINDLE_INSTALL_NEED + MARGIN)) -gt "$free" ]; then
		echo "Không đủ chỗ để giải nén: cần ${KINDLE_INSTALL_NEED} KB (+${MARGIN} KB dự phòng), còn ${free} KB. $NAME vẫn là bản cũ." >&2
		exit 1
	fi
fi
if [ -n "$FROM" ]; then
	[ -d "$FROM" ] || { echo "Không có $FROM." >&2; exit 1; }
elif [ -n "$STORE" ]; then
	# Từ máy tính (stdin) vào kho, rồi dựng bản mới ngay trong thư mục của app.
	mkdir -p "$STORE"
	SRC=$STORE/$(store_id "$NAME")
	mkdir -p "$SRC"
	tar -C "$SRC" -xf - 2> /tmp/kindle-store-tar.$$ || { cat /tmp/kindle-store-tar.$$ >&2; rm -f /tmp/kindle-store-tar.$$; exit 1; }
	# Hard link trong tar không tạo được trên FAT: tệp đó sẽ thiếu.
	if grep -qi link /tmp/kindle-store-tar.$$; then
		cat /tmp/kindle-store-tar.$$ >&2
		rm -f /tmp/kindle-store-tar.$$
		echo "Bản mới có hard link, kho trên FAT không giữ được: $NAME vẫn là bản cũ." >&2
		exit 1
	fi
	rm -f /tmp/kindle-store-tar.$$
	STAGE=$APP/.deploy-stage
	rm -rf "$STAGE"
	store_farm "$SRC" "$STAGE"
else
	mkdir -p "$STAGE"
	tar -C "$STAGE" -xf -
fi

items=""
for f in "$STAGE"/* "$STAGE"/.[!.]*; do
	[ -e "$f" ] || continue
	n=${f##*/}
	case "$n" in *[[:space:]]*) echo "Tên có khoảng trắng, không hỗ trợ: $n" >&2; exit 1 ;; esac
	if [ -d "$f" ] && [ "${MERGE#* "$n" }" != "$MERGE" ]; then
		for c in "$f"/* "$f"/.[!.]*; do
			[ -e "$c" ] || continue
			items="$items $n/${c##*/}"
		done
	else
		items="$items $n"
	fi
done
[ -n "$items" ] || { echo "Bản mới rỗng." >&2; exit 1; }

need=$(du -sk "$STAGE" | cut -f1)
# Đã nằm trên phân vùng của app: chuyển sang .deploy-new chỉ là đổi tên.
[ "$STAGE" = "$APP/.deploy-stage" ] && need=0
[ -n "$FROM" ] && need=0
free=$(df -kP "$APP" | awk 'NR == 2 { print $4 }')
if [ $((need + MARGIN)) -gt "$free" ]; then
	echo "Không đủ chỗ trên $(df -kP "$APP" | awk 'NR == 2 { print $6 }'): bản mới cần ${need} KB (+${MARGIN} KB dự phòng), còn ${free} KB. $NAME vẫn là bản cũ." >&2
	exit 1
fi

for p in $items; do
	mkdir -p "$(dirname "$NEW/$p")"
	mv "$STAGE/$p" "$NEW/$p"
done
rm -rf "$STAGE"

if pidof "$PROC" > /dev/null; then
	touch "/tmp/${PROC}_deploy"
	# shellcheck disable=SC2046
	kill $(pidof "$PROC")
	echo "Đã dừng $PROC."
	# Chờ nó thoát, có giới hạn: một process không chịu TERM không được treo deploy mãi.
	# Quá 20 s thì KILL; vẫn còn sau 5 s nữa thì bỏ: bản đang cài vẫn là bản cũ, đủ mục.
	i=0
	while pidof "$PROC" > /dev/null; do
		i=$((i + 1))
		if [ "$i" -eq 20 ]; then
			echo "$PROC chưa thoát sau 20 s: KILL." >&2
			# shellcheck disable=SC2046
			kill -9 $(pidof "$PROC") 2> /dev/null
		elif [ "$i" -ge 25 ]; then
			echo "$PROC vẫn chạy: không cài. $NAME vẫn là bản cũ." >&2
			exit 1
		fi
		sleep 1
	done
fi

swapped=""
rollback() {
	# Trả lại hết những gì trả được: một lệnh hỏng ở đây không được dừng việc trả các mục sau
	# (set -e sẽ thoát ngay, để lại bản cài thiếu mục).
	set +e
	bad=""
	for p in $swapped; do
		if [ -e "$OLD/$p" ] || [ -L "$OLD/$p" ]; then
			rm -rf "${APP:?}/$p"
			mv "$OLD/$p" "$APP/$p" || bad="$bad $p"
		fi
	done
	if [ -n "$bad" ]; then
		# .deploy-items và .deploy-old ở lại: lần deploy sau (hay titos.sh khi khởi động) trả nốt.
		echo "Đổi sang bản mới lỗi ở $1, và không trả lại được bản cũ của:$bad. $NAME có thể thiếu mục." >&2
		trap - EXIT
		rm -rf "$STAGE"
		exit 3
	fi
	rm -f "$ITEMS"
	echo "Đổi sang bản mới lỗi ở $1: đã trả lại bản cũ." >&2
	exit 1
}
# shellcheck disable=SC2086 # tên các mục không có khoảng trắng (kiểm tra ở trên)
printf '%s\n' $items > "$ITEMS"
for p in $items; do
	mkdir -p "$(dirname "$OLD/$p")" "$(dirname "$APP/$p")" || rollback "$p"
	if [ -e "$APP/$p" ] || [ -L "$APP/$p" ]; then mv "$APP/$p" "$OLD/$p" || rollback "$p"; fi
	swapped="$swapped $p"
	mv "$NEW/$p" "$APP/$p" || rollback "$p"
done
if [ -n "$KEEP" ]; then
	# .items: "o MỤC" có bản cũ trong $KEEP, "n MỤC" mới có từ bản này (trả lại = xóa nó).
	# Trước khi bỏ $ITEMS: bị ngắt lúc nào cũng còn một trong hai để trả lại bản cũ.
	mkdir -p "$OLD"
	for p in $items; do
		if [ -e "$OLD/$p" ] || [ -L "$OLD/$p" ]; then echo "o $p"; else echo "n $p"; fi
	done > "$OLD/.items"
	sync
	mv "$OLD" "$KEEP"
	rm -f "$ITEMS"
	# File cũ giống hệt file mới (font, thư viện…): cùng một inode, chỉ file đã đổi tốn chỗ.
	(cd "$KEEP" && find . -type f ! -name .items) | while read -r f; do
		f=${f#./}
		if [ -f "$APP/$f" ] && cmp -s "$KEEP/$f" "$APP/$f"; then ln -f "$APP/$f" "$KEEP/$f"; fi
	done
	echo "Giữ bản cũ ở $KEEP."
fi
rm -f "$ITEMS"
rm -rf "$OLD" "$NEW"
echo "Đã cài vào $APP."
