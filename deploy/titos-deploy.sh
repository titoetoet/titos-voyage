#! /bin/sh
# Copy apps/home/dist/ to the Kindle over SSH and start Titos again (mise run titos:deploy).
#
# The Kindle has no rsync: a tar goes to deploy/kindle-install.sh, which takes the deploy lock,
# checks the room on /var/local, puts the new files beside the old ones while Titos still runs,
# and only then stops Titos and swaps them (see that script). Titos must be stopped for the swap:
# with its libraries or fonts replaced under it, it dies of "Bus error" (the e-ink screen keeps
# the last picture, so it looks alive and takes no touch). titos.toml (and Settings.toml.old),
# .metadata.json and info.log on the Kindle are never touched; apps/ is merged, the launchers
# other deploys added stay. Files of an older version outside dist/'s items are not removed.
#
# Whatever fails once the install has begun, Titos is started again, and the status is the
# failing step's: a Kindle left with Titos stopped looks frozen.
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
HOST=${KINDLE_HOST:-kindle}
APP=${KINDLE_APP_DIR:-/var/local/titos}
DIST=$ROOT/apps/home/dist
[ -f "$DIST/VERSION" ] || { echo "No $DIST/VERSION: mise run titos:dist." >&2; exit 1; }

# Through a file, not a pipe: sh has no pipefail, a failing tar would go unnoticed.
TMP=$(mktemp)
trap 'rm -f "$TMP"' EXIT
tar -C "$DIST" -cf "$TMP" --exclude titos.toml --exclude Settings.toml --exclude Settings.toml.old \
	--exclude .metadata.json --exclude info.log .
scp -q "$ROOT/deploy/kindle-install.sh" "$HOST:/var/tmp/"

# From here on Titos may be stopped: no leaving before it is started again.
STATUS=0
FAILED=
ssh "$HOST" sh /var/tmp/kindle-install.sh "$APP" titos apps < "$TMP" || { STATUS=$?; FAILED="the install"; }
if [ $STATUS = 0 ]; then
	# What older versions left (Primitive Browser's launcher, Plato's keyboard layouts…): the
	# script an update runs too (system/scripts/post-update.sh).
	ssh "$HOST" sh "$APP/scripts/post-update.sh" "$APP" < /dev/null || { STATUS=$?; FAILED="post-update.sh (the new Titos is installed)"; }
fi
ssh "$HOST" sh -s "$APP" < "$ROOT/deploy/titos-start.sh" ||
	echo "WARNING: can't reach the Kindle to start Titos. On it: setsid sh $APP/titos.sh > /dev/null 2>&1 < /dev/null 9>&- &" >&2
if [ $STATUS != 0 ]; then
	echo "The deploy failed at $FAILED, status $STATUS. Titos was started again all the same (see above)." >&2
	# mise skips kindle:dedupe (depends_post) after a failure, and the install split the links.
	case $FAILED in
		post-update*) ssh "$HOST" sh -s < "$ROOT/deploy/kindle-dedupe.sh" || true ;;
	esac
fi
exit $STATUS
