#!/bin/sh
# probe-koa2.sh – chạy system/kual/tito/bin/probe.sh trên Oasis 2 qua SSH (chỉ đọc),
# lưu kết quả ở probe/koa2-<thời điểm>.txt (gitignore: có thông tin máy, đừng chia sẻ nguyên văn).
#   tools/probe-koa2.sh [host]     # mặc định $KINDLE_HOST hoặc "kindle"
set -eu
HOST=${1:-${KINDLE_HOST:-kindle}}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$ROOT/probe"
OUT="$ROOT/probe/koa2-$(date -u '+%Y%m%dT%H%M%SZ').txt"
ssh "$HOST" sh -s -- --stdout < "$ROOT/system/kual/tito/bin/probe.sh" > "$OUT"
echo "Xong: $OUT"
