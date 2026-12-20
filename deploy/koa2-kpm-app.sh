#!/bin/sh
# koa2-kpm-app.sh – đăng ký một launcher làm gói kpm "local" trên Oasis 2, để mở được từ ô tìm kiếm
# của UI Amazon: ;kpm launch <id>. Bản chạy trên PC của system/kpm-app.sh (Oasis 3): kpm.db dùng bảng
# STRICT mà sqlite3 của FW 5.16.2 không đọc được ("malformed database schema"), nên sửa trên PC rồi chép về.
#   deploy/koa2-kpm-app.sh add <id> <Tên> <launcher.sh trên máy>   # vd: add tito Tito /mnt/us/Applications/Tito/tito.sh
#   deploy/koa2-kpm-app.sh remove <id>
# kpm.db do kpm tạo ở lần chạy đầu (vd. `kpm list-repo`); script tự chạy nếu chưa có.
set -e
HOST=${KINDLE_HOST:-koa2}
KPM=/mnt/us/kmc/kpm
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT

ssh "$HOST" "[ -f $KPM/kpm.db ] || /var/local/kmc/bin/kpm list-repo > /dev/null"
scp -q "$HOST:$KPM/kpm.db" "$TMP/kpm.db"
cp "$TMP/kpm.db" "$TMP/kpm.db.orig"

case "$1" in
add)
    id=$2 name=$3 launcher=$4
    [ -n "$id" ] && [ -n "$name" ] && [ -n "$launcher" ] || { echo "usage: $0 add <id> <Tên> <launcher.sh>"; exit 2; }
    sqlite3 "$TMP/kpm.db" "insert or replace into installed_packages values('$id','local','$name','kindle-oasis-custom','$name (local)',0,0,0,0)"
    ssh "$HOST" "mkdir -p $KPM/packages/$id && printf '#!/bin/sh\n# Gói kpm local, tạo bởi deploy/koa2-kpm-app.sh.\nexec sh %s\n' '$launcher' > $KPM/packages/$id/launch.sh && printf '#!/bin/sh\n# Gói local: gỡ bằng deploy/koa2-kpm-app.sh remove %s\n' '$id' > $KPM/packages/$id/uninstall.sh"
    ;;
remove)
    id=$2
    [ -n "$id" ] || { echo "usage: $0 remove <id>"; exit 2; }
    sqlite3 "$TMP/kpm.db" "delete from installed_packages where id='$id' and repository='local'"
    ssh "$HOST" "rm -rf $KPM/packages/$id"
    ;;
*)
    echo "usage: $0 add <id> <Tên> <launcher.sh> | remove <id>"; exit 2
    ;;
esac

# Chép về qua file tạm rồi mv: đứt giữa chừng thì kpm.db cũ vẫn còn nguyên.
scp -q "$TMP/kpm.db" "$HOST:$KPM/kpm.db.new"
ssh "$HOST" "mv -f $KPM/kpm.db.new $KPM/kpm.db && sync"
echo "kpm (local): $(sqlite3 "$TMP/kpm.db" "select group_concat(id, ' ') from installed_packages where repository='local'")"
