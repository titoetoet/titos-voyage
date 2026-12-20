#!/bin/sh
# power-diag.sh – chạy system/scripts/power-diag.sh trên Kindle qua SSH (chỉ đọc, trừ file snapshot
# /var/local/titos/power-diag.last của nó), lưu kết quả ở probe/power-<máy>-<thời điểm>.txt.
# Chạy một lần buổi tối, một lần sáng hôm sau: lần sau so với lần trước (pin mất, số lần suspend,
# cái gì đánh thức máy).
#   tools/power-diag.sh [host]     # mặc định $KINDLE_HOST hoặc "kindle"
set -eu
HOST=${1:-${KINDLE_HOST:-kindle}}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
mkdir -p "$ROOT/probe"
OUT="$ROOT/probe/power-$HOST-$(date -u '+%Y%m%dT%H%M%SZ').txt"
ssh "$HOST" sh -s -- --stdout < "$ROOT/system/scripts/power-diag.sh" > "$OUT"
sed -n '/^===== since the last run/,/^=====/p' "$OUT" | sed '$d'
echo "Xong: $OUT"
