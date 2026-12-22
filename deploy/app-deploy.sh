#! /bin/sh
# Copy <app>/dist/ (deploy/app-dist.sh) to /var/local/<app> on the Kindle: `mise run <app>:deploy`.
# One script for all the apps on the ui crate; what differs is in <app>/contrib/app.conf.
#
# 1. deploy/kindle-install.sh installs it: staged in /var/tmp, the running app stopped only
#    once the new files are in place, never a mix of two versions (see that script).
# 2. If it stopped the app, wait for its launcher to bring Titos (or the Amazon UI) back:
#    otherwise a `mise run <app>:run` right after doesn't see Titos (titos.sh still cleaning up)
#    and Titos comes up later, over the app, taking the touches.
# 3. Remove what older versions left (CLEANUP, CLEANUP_TITOS).
# 4. The ways in: Titos' Applications menu (TITOS_APP: contrib/titos-app.sh) and the Amazon UI
#    (KPM: /mnt/us/Applications/<KPM>, a local kpm package, `;kpm launch <app>`).
# `mise run kindle:dedupe` runs after (depends_post): the install splits the app's hard links.
set -e

ID=$1
ROOT=$(cd "$(dirname "$0")/.." && pwd)
[ -n "$ID" ] && [ -f "$ROOT/apps/$ID/contrib/app.conf" ] || { echo "Usage: $0 <app> (needs <app>/contrib/app.conf)" >&2; exit 2; }
cd "$ROOT/apps/$ID"
[ -x "dist/$ID" ] || { echo "No dist/$ID: run deploy/app-dist.sh $ID first." >&2; exit 1; }

KPM=
TITOS_APP=
CLEANUP=
CLEANUP_TITOS=
# shellcheck disable=SC1091
. ./contrib/app.conf
HOST=${KINDLE_HOST:-kindle}
DIR=/var/local/$ID
TITOS_DIR=${KINDLE_APP_DIR:-/var/local/titos}

# Through a file, not a pipe: sh has no pipefail, a failing tar would go unnoticed.
TMP=$(mktemp)
trap 'rm -f "$TMP"' EXIT
tar -C dist -cf "$TMP" .
scp -q "$ROOT/deploy/kindle-install.sh" "$HOST:/var/tmp/"
ssh "$HOST" sh /var/tmp/kindle-install.sh "$DIR" "$ID" < "$TMP"

# The pattern's [x]yz: pgrep -f must not match this ssh command line itself.
first=$(printf '%s' "$ID" | cut -c1)
rest=$(printf '%s' "$ID" | cut -c2-)
ssh "$HOST" "set -e
# /tmp/${ID}_deploy: kindle-install.sh stopped the app.
i=0
[ -e /tmp/${ID}_deploy ] || i=20
rm -f /tmp/${ID}_deploy
while [ \$i -lt 20 ] && { pgrep -f '[$first]$rest/$ID.sh' >/dev/null ||
      { pgrep -f '[t]itos/titos.sh' >/dev/null && ! pidof titos >/dev/null; }; }; do
  sleep 1; i=\$((i + 1))
done
for p in $CLEANUP; do rm -rf \"$DIR/\$p\"; done
for p in $CLEANUP_TITOS; do rm -f \"$TITOS_DIR/\$p\"; done"

if [ -n "$TITOS_APP" ]; then
	ssh "$HOST" "mkdir -p '$TITOS_DIR/apps'"
	scp -q contrib/titos-app.sh "$HOST:$TITOS_DIR/apps/$TITOS_APP"
	echo "Titos' Applications menu: apps/$TITOS_APP"
fi
# The Oasis 2's kpm.db has STRICT tables its sqlite3 can't read: deploy/koa2-kpm-app.sh edits it
# on the PC (and has kpm create it if it isn't there yet). KINDLE_MODEL: mise.koa2.toml. The Voyage
# (FW 5.13.6, mise.kv.toml) has an sqlite3 at least as old: the same way.
if [ -n "$KPM" ] && { [ "$KINDLE_MODEL" = koa2 ] || [ "$KINDLE_MODEL" = kv ]; }; then
	ssh "$HOST" "mkdir -p '/mnt/us/Applications/$KPM' && rm -f '/mnt/us/documents/$KPM.sh'"
	scp -q "$ROOT/system/applications/$ID.sh" "$HOST:/mnt/us/Applications/$KPM/$ID.sh"
	KINDLE_HOST=$HOST "$ROOT/deploy/koa2-kpm-app.sh" add "$ID" "$KPM" "/mnt/us/Applications/$KPM/$ID.sh"
elif [ -n "$KPM" ]; then
	ssh "$HOST" "mkdir -p /mnt/us/custom '/mnt/us/Applications/$KPM' && rm -f '/mnt/us/documents/$KPM.sh'"
	scp -q "$ROOT/system/kpm-app.sh" "$HOST:/mnt/us/custom/"
	scp -q "$ROOT/system/applications/$ID.sh" "$HOST:/mnt/us/Applications/$KPM/$ID.sh"
	ssh "$HOST" sh /mnt/us/custom/kpm-app.sh add "$ID" "$KPM" "/mnt/us/Applications/$KPM/$ID.sh"
fi
