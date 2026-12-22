#! /bin/sh
# Runs on the Kindle after a deploy (mise run titos:deploy, titos:migrate; sh -s over SSH): starts
# Titos when it isn't running. A deploy stops it, and the e-ink screen keeps its last picture: a
# Kindle left like that looks frozen.
#   ssh kindle sh -s [/var/local/titos] < deploy/titos-start.sh
#
# The titos.sh the deploy stopped is still cleaning up for a moment, holding its lock: a new one
# started then finds "Titos' loop is already running" and leaves. So wait for the lock first.
APP=${1:-/var/local/titos}
LOCK=${TITOS_LOOP_LOCK:-/tmp/titos-loop.lock}
WAIT=${TITOS_START_WAIT:-20}

running() { pidof titos > /dev/null; }

i=0
while ! running && [ -d "$LOCK" ] && [ "$i" -lt "$WAIT" ]; do
	sleep 1
	i=$((i + 1))
done
if running; then
	echo "Titos is running."
	exit 0
fi
OTHER=$(cat "$LOCK/pid" 2> /dev/null)
if [ -n "$OTHER" ] && grep -q 'titos\.sh' "/proc/$OTHER/cmdline" 2> /dev/null; then
	echo "titos.sh is running, Titos isn't: an app is open. Titos (the new one) comes when it closes."
	exit 0
fi
# 9>&-: the deploy lock (/tmp/kindle-deploy.lock) must not stay open in Titos.
setsid sh "$APP/titos.sh" > /dev/null 2>&1 < /dev/null 9>&- &
i=0
while ! running && [ "$i" -lt "$WAIT" ]; do
	sleep 1
	i=$((i + 1))
done
if running; then
	echo "Started Titos."
else
	# Not a failure of the deploy: what follows it (kindle:dedupe) must still run.
	echo "WARNING: Titos didn't start. See $APP/info.log, then: setsid sh $APP/titos.sh > /dev/null 2>&1 < /dev/null 9>&- &" >&2
fi
