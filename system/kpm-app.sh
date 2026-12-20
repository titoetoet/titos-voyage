#!/bin/sh
# kpm-app.sh – đăng ký một launcher ở /mnt/us/Applications/<Tên>/ làm gói kpm "local",
# để mở được bằng ô tìm kiếm của UI Amazon: ;kpm launch <id>
# Chạy trên Kindle (cài ở /mnt/us/custom/kpm-app.sh):
#   sh /mnt/us/custom/kpm-app.sh add <id> <Tên> <launcher.sh>   # vd: add titos Titos /mnt/us/Applications/Titos/titos.sh
#   sh /mnt/us/custom/kpm-app.sh remove <id>
# kpm launch chỉ cần một dòng trong installed_packages và packages/<id>/launch.sh.
# repository = "local" không có trong bảng repositories, nên kpm update/upgrade không đụng tới.
# Đã thử trên máy với kpm 0.2.4 (2026-12-05).
set -e
KPM=/mnt/us/kmc/kpm
DB=$KPM/kpm.db

case "$1" in
add)
    id=$2 name=$3 launcher=$4
    [ -n "$id" ] && [ -n "$name" ] && [ -n "$launcher" ] || { echo "usage: $0 add <id> <Tên> <launcher.sh>"; exit 2; }
    mkdir -p "$KPM/packages/$id"
    printf '#!/bin/sh\n# Gói kpm local, tạo bởi kpm-app.sh (kindle-oasis-custom).\nexec sh %s\n' "$launcher" > "$KPM/packages/$id/launch.sh"
    printf '#!/bin/sh\n# Gói local: gỡ bằng kpm-app.sh remove %s\n' "$id" > "$KPM/packages/$id/uninstall.sh"
    sqlite3 "$DB" "insert or replace into installed_packages values('$id','local','$name','kindle-oasis-custom','$name (local)',0,0,0,0)"
    echo "kpm: $id -> $launcher"
    ;;
remove)
    id=$2
    [ -n "$id" ] || { echo "usage: $0 remove <id>"; exit 2; }
    sqlite3 "$DB" "delete from installed_packages where id='$id' and repository='local'"
    rm -rf "${KPM:?}/packages/$id"
    ;;
*)
    echo "usage: $0 add <id> <Tên> <launcher.sh> | remove <id>"; exit 2
    ;;
esac
