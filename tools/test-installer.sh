#! /bin/sh
# Host test of the installer (system/install/installer.sh, inside the built Titos.sh) and of
# scripts/autostart.sh, without a Kindle: a fake release served over HTTPS on 127.0.0.1 (a
# certificate made here, which curl is told to trust: the installer takes nothing but https), and
# /var/local, /mnt/us, /proc/usid moved into a temporary folder (installer.sh's TITOS_*).
#   tools/test-installer.sh        (mise run installer:test)
# shellcheck disable=SC2034 # out, status: read by check's eval
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/titos-installer-test.XXXXXX")
SERVER=
trap '[ -n "$SERVER" ] && kill $SERVER 2> /dev/null; rm -rf "$WORK"' EXIT
FAILED=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; FAILED=1; }
check() { if eval "$2"; then ok "$1"; else bad "$1"; fi; }

sh "$ROOT/deploy/installer-build.sh" "$WORK/site" > /dev/null
INSTALLER=$WORK/installer.sh
cp "$ROOT/system/install/installer.sh" "$INSTALLER"

# ------------------------------------------------------------------ Titos.sh, as sh_integration uses it

# Sourced (as the hooks are): nothing runs by itself, and the installer it writes is installer.sh.
out=$(cd "$WORK" && sh -c '. ./site/Titos.sh; type on_install on_run on_remove' 2>&1)
check "Titos.sh sourced: defines the three hooks" 'echo "$out" | grep -q "on_remove is a"'
(cd "$WORK" && TMPDIR=$WORK sh -c '. ./site/Titos.sh; titos_installer') > "$WORK/extracted.sh"
check "Titos.sh carries installer.sh unchanged" 'cmp -s "$WORK/extracted.sh" "$INSTALLER"'

# ------------------------------------------------------------------ a fake release

REL=$WORK/release
PKGSRC=$WORK/pkg
mkdir -p "$PKGSRC/titos/scripts" "$PKGSRC/titos/apps" "$PKGSRC/settings" "$REL"
echo "0.9.0 4242 abc1234" > "$PKGSRC/titos/VERSION"
printf '#! /bin/sh\necho titos\n' > "$PKGSRC/titos/titos"
chmod +x "$PKGSRC/titos/titos"
echo 'echo loop' > "$PKGSRC/titos/titos.sh"
echo 'echo settings' > "$PKGSRC/titos/apps/settings.sh"
printf '#! /bin/sh\n' > "$PKGSRC/settings/settings"
cp "$ROOT/deploy/kindle-install.sh" "$ROOT/system/scripts/post-update.sh" "$ROOT/system/scripts/kindle-setup.sh" \
	"$ROOT/system/scripts/autostart.sh" "$ROOT/system/scripts/kindle-model.sh" "$PKGSRC/titos/scripts/"
mkdir -p "$PKGSRC/titos/scripts/kindle/progress" "$PKGSRC/titos/scripts/kv"
cp "$ROOT/system/kv/store.sh" "$ROOT/system/kv/emergency.sh" "$PKGSRC/titos/scripts/kv/"
cp "$ROOT/system/custom-mode.sh" "$ROOT/system/kaf-holder.lua" "$ROOT/system/progress.sh" "$ROOT/system/kpm-app.sh" \
	"$ROOT/system/upstart/titos.conf" "$PKGSRC/titos/scripts/kindle/"
cp "$ROOT/system/progress/layout.sh" "$PKGSRC/titos/scripts/kindle/progress/"
cp "$ROOT/system/emergency.sh" "$PKGSRC/titos/scripts/kindle/titos-autostart.sh"
cp "$ROOT/system/applications/titos.sh" "$PKGSRC/titos/scripts/kindle/titos-launcher.sh"
# The apps' app.conf, as deploy/titos-release.sh packs them, and one more app (Notes: KPM).
mkdir -p "$PKGSRC/titos/scripts/app-conf" "$PKGSRC/notes"
cp "$ROOT/apps/settings/contrib/app.conf" "$PKGSRC/titos/scripts/app-conf/settings.conf"
cp "$ROOT/apps/notes/contrib/app.conf" "$PKGSRC/titos/scripts/app-conf/notes.conf"
printf '#! /bin/sh\n' > "$PKGSRC/notes/notes"
tar -C "$PKGSRC" -czf "$REL/titos-0.9.0-b4242-oasis2.tar.gz" titos settings notes
SIZE=$(stat -c %s "$REL/titos-0.9.0-b4242-oasis2.tar.gz")
SHA=$(sha256sum "$REL/titos-0.9.0-b4242-oasis2.tar.gz" | cut -d ' ' -f 1)
manifest() {
	cat > "$REL/latest.json" <<- EOF
	{
	  "version": "0.9.0",
	  "build": 4242,
	  "notes": "Test.",
	  "min_build": 0,
	  "packages": {
	    "oasis2": {
	      "url": "${2:-titos-0.9.0-b4242-oasis2.tar.gz}",
	      "size": $SIZE,
	      "sha256": "$1",
	      "minisig": "titos-0.9.0-b4242-oasis2.tar.gz.minisig",
	      "unpacked": 100
	    }
	  }
	}
	EOF
}
manifest "$SHA"

# HTTPS, with a certificate of its own for 127.0.0.1; curl (the installer's too) trusts it.
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=127.0.0.1 -addext subjectAltName=IP:127.0.0.1 \
	-keyout "$WORK/key.pem" -out "$WORK/cert.pem" > /dev/null 2>&1
export CURL_CA_BUNDLE=$WORK/cert.pem
python3 -I - "$REL" "$WORK/cert.pem" "$WORK/key.pem" "$WORK/port" > /dev/null 2>&1 <<- 'EOF2' &
	import functools, http.server, os, ssl, sys
	class Handler(http.server.SimpleHTTPRequestHandler):
	    # /to-http/<file>: sent on to the same file over plain http (HTTP_PORT, written later).
	    def do_GET(self):
	        if self.path.startswith("/to-http/"):
	            port = open(sys.argv[4] + ".http").read().strip()
	            self.send_response(302)
	            self.send_header("Location", "http://127.0.0.1:%s/%s" % (port, self.path[9:]))
	            self.end_headers()
	        else:
	            super().do_GET()
	handler = functools.partial(Handler, directory=sys.argv[1])
	server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
	context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
	context.load_cert_chain(sys.argv[2], sys.argv[3])
	server.socket = context.wrap_socket(server.socket, server_side=True)
	open(sys.argv[4] + ".new", "w").write(str(server.server_address[1]))
	os.rename(sys.argv[4] + ".new", sys.argv[4])
	server.serve_forever()
EOF2
SERVER=$!
i=0
until [ -s "$WORK/port" ] && curl -fs -o /dev/null "https://127.0.0.1:$(cat "$WORK/port")/latest.json"; do
	i=$((i + 1)); [ $i -lt 50 ] || { echo "The test server didn't start." >&2; exit 1; }; sleep 0.1
done
PORT=$(cat "$WORK/port")
# The same files over plain http, for the redirect the installer must not follow.
python3 -I - "$REL" "$WORK/port.http" > /dev/null 2>&1 <<- 'EOF2' &
	import functools, http.server, os, sys
	handler = functools.partial(http.server.SimpleHTTPRequestHandler, directory=sys.argv[1])
	server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
	open(sys.argv[2] + ".new", "w").write(str(server.server_address[1]))
	os.rename(sys.argv[2] + ".new", sys.argv[2])
	server.serve_forever()
EOF2
SERVER="$SERVER $!"
i=0
until [ -s "$WORK/port.http" ] && curl -fsL -o /dev/null "https://127.0.0.1:$PORT/to-http/latest.json"; do
	i=$((i + 1)); [ $i -lt 50 ] || { echo "The test's http server didn't start." >&2; exit 1; }; sleep 0.1
done

# One Kindle: /var/local, /mnt/us, /proc/usid. $1: a serial number.
kindle() {
	K=$WORK/kindle
	rm -rf "$K"
	mkdir -p "$K/var/local" "$K/us/documents" "$K/state" "$K/lib"
	echo "$1" > "$K/usid"
	export TITOS_RELEASES="https://127.0.0.1:$PORT/" TITOS_LOCAL=$K/var/local TITOS_USERSTORE=$K/us TITOS_USID=$K/usid TITOS_LIB=$K/lib \
		TITOS_STATE=$K/state TITOS_HANDOFF_FILE=$K/handoff.json TITOS_QUIET=1 TITOS_NO_START=1 \
		TITOS_EMERGENCY=$K/us/emergency.sh TITOS_AUTOSTART=$K/us/custom/titos-autostart.sh TITOS_UPSTART=$K/upstart-titos.conf
}

# ------------------------------------------------------------------ install

kindle B013050000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Voyage: Titos installed" '[ -x "$K/var/local/titos/titos" ] && [ -f "$K/var/local/titos/VERSION" ]'
check "Voyage: the apps beside it" '[ -f "$K/var/local/settings/settings" ]'
check "Voyage: /mnt/us/custom set up" '[ -f "$K/us/custom/custom-mode.sh" ] && [ -f "$K/us/custom/titos-autostart.sh" ] && [ -f "$K/us/custom/progress/layout.sh" ]'
check "Voyage: opens at startup, nothing asked" 'grep -q "titos-autostart.sh" "$K/us/emergency.sh" && ! [ -e "$K/var/local/titos/.welcome" ] && ! [ -e "$K/handoff.json" ]'
check "Voyage: nothing left behind" '! [ -e "$K/var/local/.titos-install" ] && ! [ -e "$K/us/.titos-install" ] && ! [ -e "$K/state/titos-installer.lock" ]'
check "Voyage: no error in the Library" '! [ -e "$K/us/documents/Titos install - error.txt" ]'

# Again (the Library indexed Titos.sh again): nothing downloaded, nothing changed.
touch "$K/var/local/titos/mark"
kill -STOP $SERVER
TITOS_QUIET=1 sh "$INSTALLER" install > /dev/null 2>&1
kill -CONT $SERVER
check "Installed already: left as it is" '[ -f "$K/var/local/titos/mark" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'

# The other Kindles, those Titos' code knows too: refused, nothing installed, whatever the firmware.
for k in "G000WP0000000000 Oasis 3" "G000LP0000000000 Oasis 2" "G003460000000000 Paperwhite 12" "B0D4000000000000 Paperwhite 2"; do
	for lib in none ld-linux.so.3 ld-linux-armhf.so.3; do
		kindle "${k%% *}"
		[ $lib = none ] || : > "$K/lib/$lib"
		sh "$INSTALLER" install > /dev/null 2>&1 || true
		check "${k#* } ($lib): refused, nothing installed" '! [ -e "$K/var/local/titos" ] && ! [ -e "$K/us/emergency.sh" ] && grep -q "Kindle Voyage only" "$K/us/documents/Titos install - error.txt"'
	done
done

# A Voyage whose characters 4 to 6 are a Paperwhite 12's code (3H5), on its soft-float firmware.
kindle B0133H5000000000
: > "$K/lib/ld-linux.so.3"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Voyage (B0133H5…): installed, the oasis2 package" '[ -x "$K/var/local/titos/titos" ] && grep -q "4242, oasis2" "$K/us/titos-install.log"'

# A Voyage never takes the hard-float package (not built for its Cortex-A9): refused on a
# hard-float firmware (there is none for it).
kindle B0133H5000000000
: > "$K/lib/ld-linux-armhf.so.3"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Voyage on a hard-float firmware: refused" '! [ -e "$K/var/local/titos" ] && grep -q "isn.t one Titos runs on" "$K/us/documents/Titos install - error.txt"'

kindle B0000000000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Another Kindle: refused, nothing installed" '! [ -e "$K/var/local/titos" ] && grep -q "isn.t one Titos runs on" "$K/us/documents/Titos install - error.txt"'

manifest 0000000000000000000000000000000000000000000000000000000000000000
kindle B013050000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Damaged download: refused, nothing installed" '! [ -e "$K/var/local/titos" ] && ! [ -e "$K/var/local/settings" ] && grep -q "damaged" "$K/us/documents/Titos install - error.txt"'
manifest "$SHA"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Tried again: installed, the error gone" '[ -x "$K/var/local/titos/titos" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'

# https only: the releases' address, and the download the manifest names.
kindle B013050000000000
TITOS_RELEASES="http://127.0.0.1:$PORT/" sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Releases over http: refused, nothing fetched" '! [ -e "$K/var/local/titos" ] && ! [ -e "$K/us/.titos-install/latest.json" ] && grep -q "isn.t https" "$K/us/documents/Titos install - error.txt"'
for url in "http://127.0.0.1:$PORT/titos-0.9.0-b4242-oasis2.tar.gz" "ftp://127.0.0.1/titos-0.9.0-b4242-oasis2.tar.gz"; do
	manifest "$SHA" "$url"
	kindle B013050000000000
	sh "$INSTALLER" install > /dev/null 2>&1 || true
	check "Manifest naming a download over ${url%%:*}: refused, nothing downloaded" '! [ -e "$K/var/local/titos" ] && ! ls "$K/us/.titos-install" | grep -q titos- && grep -q "isn.t https" "$K/us/documents/Titos install - error.txt"'
done
# An https address that redirects to http (the test's curl follows it, see above): not followed.
manifest "$SHA" "https://127.0.0.1:$PORT/to-http/titos-0.9.0-b4242-oasis2.tar.gz"
kindle B013050000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Download redirected from https to http: not followed, nothing installed" '! [ -e "$K/var/local/titos" ] && grep -q "stopped" "$K/us/documents/Titos install - error.txt"'
manifest "$SHA" "https://127.0.0.1:$PORT/titos-0.9.0-b4242-oasis2.tar.gz"
kindle B013050000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Manifest naming a download over https: installed" '[ -x "$K/var/local/titos/titos" ]'
manifest "$SHA"
kindle B013050000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true

# ------------------------------------------------------------------ autostart.sh

AS=$K/var/local/titos/scripts/autostart.sh
sh "$AS" on > /dev/null
check "autostart on: emergency.sh calls titos-autostart.sh" 'grep -q "titos-autostart.sh" "$K/us/emergency.sh" && sh "$AS" status > /dev/null'
sh "$AS" on > /dev/null
check "autostart on twice: one block" '[ "$(grep -c "titos-autostart.sh" "$K/us/emergency.sh")" = 1 ]'
sh "$AS" off > /dev/null
check "autostart off: Titos' emergency.sh gone" '! [ -e "$K/us/emergency.sh" ] && ! sh "$AS" status > /dev/null'

printf '#!/bin/sh\necho theirs\nexit 0\n' > "$K/us/emergency.sh"
sh "$AS" on > /dev/null
check "someone else's emergency.sh: the block goes before their exit" '[ "$(sed -n 2p "$K/us/emergency.sh")" = "# >>> titos autostart (Settings > This Kindle > Open at startup)" ] && grep -q "echo theirs" "$K/us/emergency.sh"'
sh "$AS" off > /dev/null
check "someone else's emergency.sh: theirs again, as it was" '[ "$(cat "$K/us/emergency.sh")" = "$(printf "#!/bin/sh\necho theirs\nexit 0")" ]'

cp "$ROOT/system/emergency.sh" "$K/us/emergency.sh"
check "Titos' older emergency.sh counts as on" 'sh "$AS" status > /dev/null'
sh "$AS" on > /dev/null
check "Titos' older emergency.sh: replaced by the block" '! grep -q titos-autostarted "$K/us/emergency.sh" && grep -q "titos autostart" "$K/us/emergency.sh"'
cp "$ROOT/system/emergency.sh" "$K/us/emergency.sh"
sh "$AS" off > /dev/null
check "Titos' older emergency.sh: off takes it away" '! [ -e "$K/us/emergency.sh" ]'

echo G00346000000000 > "$K/usid"
FLAG=$K/var/local/titos/autostart
sh "$AS" on > /dev/null
check "Paperwhite 12: an upstart job and the flag, not emergency.sh" '[ -f "$K/upstart-titos.conf" ] && [ -f "$FLAG" ] && ! [ -e "$K/us/emergency.sh" ] && sh "$AS" status > /dev/null'
check "Paperwhite 12: the job reads the flag" 'grep -q "/var/local/titos/autostart" "$K/upstart-titos.conf"'
touch -d @1 "$K/upstart-titos.conf"
sh "$AS" off > /dev/null
check "Paperwhite 12: off takes the flag away, the job stays untouched" '! [ -e "$FLAG" ] && [ "$(stat -c %Y "$K/upstart-titos.conf")" = 1 ] && ! sh "$AS" status > /dev/null'
sh "$AS" on > /dev/null
check "Paperwhite 12: on again, only the flag" '[ -f "$FLAG" ] && [ "$(stat -c %Y "$K/upstart-titos.conf")" = 1 ] && sh "$AS" status > /dev/null'

# An older job (before 2026-12-19: no flag, always on): on, and off replaces it once.
grep -v "titos/autostart" "$ROOT/system/upstart/titos.conf" > "$K/upstart-titos.conf"
rm -f "$FLAG"
check "Paperwhite 12: an older job counts as on" 'sh "$AS" status > /dev/null'
sh "$AS" off > /dev/null
check "Paperwhite 12: off replaces an older job with one that reads the flag" 'grep -q "/var/local/titos/autostart" "$K/upstart-titos.conf" && ! sh "$AS" status > /dev/null'
sh "$AS" purge > /dev/null
check "Paperwhite 12: purge takes the job away" '! [ -e "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ]'

# The root file system, with a fake mntroot (and /proc/mounts): left writable is said, not hidden.
mkdir -p "$WORK/bin"
cat > "$WORK/bin/mntroot" <<- 'EOF2'
	#! /bin/sh
	# $1 rw|ro; MNTROOT_STUCK=1: ro fails (busy), as on a Kindle with a file open for writing.
	[ "$1" = ro ] && [ "${MNTROOT_STUCK:-0}" = 1 ] && { echo "mount: / is busy" >&2; exit 1; }
	echo "/dev/root / ext3 $1,relatime 0 0" > "$TITOS_MOUNTS"
	# MNTROOT_KILL=TERM…: autostart.sh gets that signal while / is writable.
	[ "$1" = rw ] && [ -n "$MNTROOT_KILL" ] && kill -s "$MNTROOT_KILL" $PPID
	exit 0
EOF2
chmod +x "$WORK/bin/mntroot"
export TITOS_MOUNTS=$K/mounts
# The battery and the charger: $1 %, $2 the charger (1: plugged in).
# As on the Paperwhite 12: the battery's own `online` is 1 (it is there), whatever the charger.
power() {
	mkdir -p "$K/power/bd71827_bat" "$K/power/bd71827_ac" "$K/power/Wireless" "$K/power/unknown"
	echo "$1" > "$K/power/bd71827_bat/capacity"
	echo Discharging > "$K/power/bd71827_bat/status"
	echo 1 > "$K/power/bd71827_bat/online"
	echo Battery > "$K/power/bd71827_bat/type"
	echo "$2" > "$K/power/bd71827_ac/online"
	echo Mains > "$K/power/bd71827_ac/type"
	echo 0 > "$K/power/Wireless/online"
	echo Wireless > "$K/power/Wireless/type"
	# A node that doesn't say what it is: not a charger.
	echo 1 > "$K/power/unknown/online"
}
export TITOS_POWER=$K/power
echo "/dev/root / ext3 ro,relatime 0 0" > "$TITOS_MOUNTS"
# Not on the charger and the battery low, or unreadable: the root file system isn't written.
power 29 0
status=0
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1 || status=$?
check "Paperwhite 12, battery 29 % (its own online 1), no charger: exit status 3, nothing written, no flag" '[ $status = 3 ] && ! [ -e "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ] && grep -q " ro," "$TITOS_MOUNTS" && ! sh "$AS" status > /dev/null'
# A battery node that says neither its name nor its type right, online 1: still no charger.
mkdir -p "$K/power/main-battery"
echo 1 > "$K/power/main-battery/online"
echo Battery > "$K/power/main-battery/type"
echo 12 > "$K/power/main-battery/capacity"
status=0
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1 || status=$?
check "Paperwhite 12, a battery node online, 12 %: exit status 3, nothing written" '[ $status = 3 ] && ! [ -e "$K/upstart-titos.conf" ] && grep -q " ro," "$TITOS_MOUNTS"'
power 5 0
echo 1 > "$K/power/Wireless/online"
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1
check "Paperwhite 12, battery 5 % on a wireless charger: job installed" '[ -f "$K/upstart-titos.conf" ]'
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1
rm -rf "$K/power"
status=0
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1 || status=$?
check "Paperwhite 12, battery unreadable: exit status 3, nothing written" '[ $status = 3 ] && ! [ -e "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ]'
power 5 1
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1
check "Paperwhite 12, battery 5 % on the charger: job installed" '[ -f "$K/upstart-titos.conf" ] && [ -f "$FLAG" ] && grep -q " ro," "$TITOS_MOUNTS"'
power 5 0
status=0
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1 || status=$?
check "Paperwhite 12, purge with the battery low: exit status 3, the job stays, off all the same" '[ $status = 3 ] && [ -f "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ] && ! sh "$AS" status > /dev/null'
power 30 0
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1
check "Paperwhite 12, battery 30 %: purge takes the job away" '! [ -e "$K/upstart-titos.conf" ]'
echo "/dev/root / ext3 ro,relatime 0 0" > "$TITOS_MOUNTS"
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1
check "Paperwhite 12, mntroot: job installed, / read-only again" '[ -f "$K/upstart-titos.conf" ] && grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$K/var/local/titos/rootfs-writable" ]'
rm -f "$K/upstart-titos.conf"
status=0
PATH=$WORK/bin:$PATH MNTROOT_STUCK=1 sh "$AS" on > /dev/null 2>&1 || status=$?
check "Paperwhite 12, mntroot ro failing: exit status 1, said in info.log and rootfs-writable" '[ $status = 1 ] && [ -f "$K/var/local/titos/rootfs-writable" ] && grep -q "STILL WRITABLE" "$K/var/local/titos/info.log"'
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1
check "Paperwhite 12, mntroot working again: read-only, the warning gone" 'grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$K/var/local/titos/rootfs-writable" ]'

# Stopped by a signal between `mntroot rw` and `mntroot ro` (installing the job, removing it):
# read-only again before going, nothing half-written.
power 80 0
for sig in TERM HUP INT; do
	rm -f "$K/upstart-titos.conf" "$FLAG"
	status=0
	PATH=$WORK/bin:$PATH MNTROOT_KILL=$sig sh "$AS" on > /dev/null 2>&1 || status=$?
	check "Paperwhite 12, $sig while / is writable (on): read-only again, exit status 1, no half job, no flag" '[ $status = 1 ] && grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$K/upstart-titos.conf.new" ] && ! [ -e "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ] && ! [ -e "$K/var/local/titos/rootfs-writable" ] && grep -q "stopped by a signal" "$K/var/local/titos/info.log"'
done
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1
status=0
PATH=$WORK/bin:$PATH MNTROOT_KILL=TERM sh "$AS" purge > /dev/null 2>&1 || status=$?
check "Paperwhite 12, TERM while / is writable (purge): read-only again, exit status 1" '[ $status = 1 ] && grep -q " ro," "$TITOS_MOUNTS"'
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1
rm -rf "$K/power"

# A Voyage whose serial reads as a Paperwhite 12's in characters 4 to 6 (B0133H5…, B0533W…): the
# block in emergency.sh, as on the Oasis, never the upstart job (nor mntroot, which fails here).
rm -f "$K/upstart-titos.conf" "$FLAG"
for serial in B0133H5000000000 90533W0000000000; do
	echo "$serial" > "$K/usid"
	PATH=$WORK/bin:$PATH MNTROOT_STUCK=1 sh "$AS" on > /dev/null 2>&1
	check "Voyage $serial: emergency.sh, no upstart job, / untouched" 'grep -q "titos-autostart.sh" "$K/us/emergency.sh" && ! [ -e "$K/upstart-titos.conf" ] && ! [ -e "$FLAG" ] && grep -q " ro," "$TITOS_MOUNTS"'
	PATH=$WORK/bin:$PATH MNTROOT_STUCK=1 sh "$AS" purge > /dev/null 2>&1
	check "Voyage $serial: purge, emergency.sh only" '! [ -e "$K/us/emergency.sh" ] && grep -q " ro," "$TITOS_MOUNTS"'
done
unset TITOS_MOUNTS TITOS_POWER
echo B013050000000000 > "$K/usid"

# ------------------------------------------------------------------ one list of Kindles

# The device codes and the two kinds of serial numbers: the same in device.rs, kindle-model.sh and
# installer.sh (a code in one list only would send that Kindle down another one's path).
. "$ROOT/system/scripts/kindle-model.sh"
# installer.sh's platform(), alone (the installer itself runs when sourced).
awk '/^platform\(\) \{/ { on = 1 } on { print } on && /^}/ { exit }' "$INSTALLER" > "$WORK/platform.sh"
python3 -I - "$ROOT/crates/graphics/src/device.rs" > "$WORK/serials" <<- 'EOF2'
	import re, sys
	src = open(sys.argv[1]).read()
	for model in ("koa2", "koa3", "pw12", "kv"):
	    body = re.search(r"const %s_CODES[^=]*= \[([^\]]*)\]" % model.upper(), src).group(1)
	    for c in re.findall(r'"([0-9A-Z]+)"', body):
	        if model == "kv":
	            print(model, "B0%s000000000000" % c)
	            print(model, "90%s000000000000" % c.lower())
	            print("none", "G0%s0000000000" % c)
	        else:
	            print(model, "G00%s0000000000" % c)
	            # The same characters 4 to 6 in an old serial: never this model.
	            print("none", "B0D%s0000000000" % c)
EOF2
mismatch=""
while read -r want serial; do
	printf %s "$serial" > "$WORK/usid1"
	got=$(kindle_model "$WORK/usid1" || echo none)
	case $want in kv) plat=oasis2 ;; *) plat=none ;; esac
	gotplat=$(USID=$WORK/usid1 sh -c '. "$1"; platform' _ "$WORK/platform.sh" || echo none)
	[ "$got" = "$want" ] && [ "$gotplat" = "$plat" ] || mismatch="$mismatch $serial($want: $got, $gotplat)"
done < "$WORK/serials"
[ -s "$WORK/serials" ] || mismatch="no codes read from device.rs"
check "device.rs, kindle-model.sh and installer.sh agree on every serial" '[ -z "$mismatch" ] || { echo "  $mismatch"; false; }'

# ------------------------------------------------------------------ remove (on_remove)

sh "$AS" on > /dev/null
cp "$WORK/site/Titos.sh" "$K/us/documents/Titos(1).sh"
sh "$INSTALLER" remove
check "One copy of Titos.sh deleted, another left: still opens at startup" 'sh "$AS" status > /dev/null'
rm -f "$K/us/documents/Titos(1).sh"
sh "$INSTALLER" remove
check "Titos.sh deleted from the Library: no longer opens at startup" '! sh "$AS" status > /dev/null && [ -x "$K/var/local/titos/titos" ]'

# ------------------------------------------------------------------ the KPM package (;kpm install titos)

check "kpm.json: the package titos, its artifact beside it" 'python3 -I -c "import json,sys,os; m=json.load(open(sys.argv[1])); a=m[\"packages\"][\"titos\"][\"artifacts\"][0]; sys.exit(not (m[\"manifest_version\"] == 2 and os.path.exists(os.path.join(os.path.dirname(sys.argv[1]), a[\"url\"])) and a[\"supported_platforms\"] == [\"kindlepw2\"]))" "$WORK/site/kpm.json"'
kindle B013050000000000
PKGDIR=$K/us/kmc/kpm/packages/titos
mkdir -p "$PKGDIR"
tar -C "$PKGDIR" -xzf "$WORK"/site/titos_*.kpkg
check "The package: manifest, hooks and Titos.sh" '[ -f "$PKGDIR/manifest.json" ] && [ -f "$PKGDIR/install.sh" ] && [ -f "$PKGDIR/launch.sh" ] && [ -f "$PKGDIR/uninstall.sh" ] && cmp -s "$PKGDIR/Titos.sh" "$WORK/site/Titos.sh"'
# As kpm runs it: from the package's folder. The installer goes on in the background.
(cd "$PKGDIR" && sh install.sh > /dev/null)
i=0
while [ $i -lt 100 ] && ! { [ -x "$K/var/local/titos/titos" ] && ! [ -e "$K/state/titos-installer.lock" ]; }; do sleep 0.2; i=$((i + 1)); done
check "kpm install: Titos in the Library" 'cmp -s "$K/us/documents/Titos.sh" "$WORK/site/Titos.sh"'
check "kpm install: Titos installed in the background" '[ -x "$K/var/local/titos/titos" ] && [ -f "$K/var/local/settings/settings" ]'
check "kpm install: no local kpm package of the same id over it" '! [ -e "$K/us/Applications/Titos/titos.sh" ]'
sh "$K/var/local/titos/scripts/autostart.sh" on > /dev/null
(cd / && sh "$PKGDIR/uninstall.sh" > /dev/null)
check "kpm uninstall: out of the Library, no longer at startup, Titos kept" '! [ -e "$K/us/documents/Titos.sh" ] && ! sh "$K/var/local/titos/scripts/autostart.sh" status > /dev/null && [ -x "$K/var/local/titos/titos" ]'

# ------------------------------------------------------------------ purge (Titos taken off the Kindle)

# A Kindle with Titos installed and used: notes, settings, an API key, a version kept by an update,
# someone else's things in /var/local and /mnt/us/custom, a book. $1: a serial number, put in once
# it is installed (the installer takes the Voyage only).
used_kindle() {
	kindle B013050000000000
	PBIN=$K/bin
	mkdir -p "$PBIN"
	# The Amazon UI's job: running, unless $K/gui says otherwise. By its path: installer.sh looks in
	# /usr/sbin before $PATH, and a container can have an initctl there that says nothing.
	printf '#! /bin/sh\necho "lab126_gui $(cat "%s" 2> /dev/null || echo start/running, process 1)"\n' "$K/gui" > "$PBIN/initctl"
	chmod +x "$PBIN/initctl"
	export TITOS_INITCTL=$PBIN/initctl
	export TITOS_LOOP_LOCK=$K/loop.lock
	PATH=$PBIN:$PATH sh "$INSTALLER" install > /dev/null 2>&1 || true
	echo "$1" > "$K/usid"
	L=$K/var/local
	mkdir -p "$L/notes/data/sub" "$L/titos/feeds" "$L/titos/.prev" "$L/system" "$L/calendar" "$K/us/flashcards" "$K/us/Applications/Notes"
	echo "theme = 1" > "$L/titos/titos.toml"
	echo "key" > "$L/titos/ai.toml"
	echo "a note" > "$L/notes/data/a.md"
	echo "another" > "$L/notes/data/sub/b.md"
	echo "size = 2" > "$L/settings/settings.prefs"
	echo "amazon" > "$L/system/keep"
	# Named by the last update, but not an app's folder (no calendar/calendar): never removed.
	printf 'titos\ncalendar\n../system\n' > "$L/titos/.prev/.dirs"
	echo "not Titos'" > "$L/calendar/keep"
	echo "book" > "$K/us/documents/book.epub"
	echo "deck" > "$K/us/flashcards/deck.tsv"
	echo "theirs" > "$K/us/custom/theirs.sh"
	echo "ON" > "$K/us/custom/custom-mode.log"
	echo "launcher" > "$K/us/Applications/Notes/notes.sh"
	cp "$WORK/site/Titos.sh" "$K/us/documents/Titos.sh"
}
purge() {
	status=0
	PATH=$PBIN:$PATH sh "$INSTALLER" "${1:-purge}" > /dev/null 2>&1 || status=$?
	DATA=$(ls "$K"/us/titos-uninstall-*.tar.gz 2> /dev/null | head -n 1)
}
all_there() {
	[ -x "$L/titos/titos" ] && [ -f "$L/settings/settings" ] && [ -f "$L/notes/data/a.md" ] && [ -f "$L/titos/titos.toml" ] &&
		[ -f "$K/us/custom/custom-mode.sh" ] && [ -f "$K/us/documents/Titos.sh" ]
}

used_kindle B013050000000000
check "purge, before: opens at startup, set up on /mnt/us" 'all_there && grep -q titos-autostart "$K/us/emergency.sh"'
purge
check "purge: exit status 0, Titos' and its apps' folders gone" '[ $status = 0 ] && ! [ -e "$L/titos" ] && ! [ -e "$L/settings" ] && ! [ -e "$L/notes" ] && ! [ -e "$L/.titos-install" ]'
check "purge: what isn't Titos' in /var/local stays" '[ -f "$L/system/keep" ] && [ -f "$L/calendar/keep" ]'
check "purge: the notes and settings saved on the drive, paths from /" '[ -n "$DATA" ] && tar -tzf "$DATA" > "$K/saved" && grep -qx var/local/notes/data/sub/b.md "$K/saved" && grep -qx var/local/titos/titos.toml "$K/saved" && grep -qx var/local/settings/settings.prefs "$K/saved"'
check "purge: the saved notes read back the same" 'mkdir -p "$K/back" && tar -C "$K/back" -xzf "$DATA" && [ "$(cat "$K/back/var/local/notes/data/sub/b.md")" = another ]'
check "purge: no API key nor program in the saved file" '! grep -q -e ai.toml -e "titos/titos$" -e VERSION "$K/saved" && ! [ -e "$DATA.part" ]'
check "purge: no longer opens at startup" '! [ -e "$K/us/emergency.sh" ]'
check "purge: Titos' files on /mnt/us gone, someone else's kept" '! [ -e "$K/us/custom/custom-mode.sh" ] && ! [ -e "$K/us/custom/custom-mode.log" ] && ! [ -e "$K/us/custom/progress" ] && ! [ -e "$K/us/custom/titos-autostart.sh" ] && [ -f "$K/us/custom/theirs.sh" ] && ! [ -e "$K/us/Applications/Notes" ] && ! [ -e "$K/us/documents/Titos.sh" ]'
check "purge: the books and flashcards untouched" '[ -f "$K/us/documents/book.epub" ] && [ -f "$K/us/flashcards/deck.tsv" ]'
check "purge: said in the Library (the AI key isn't saved), nothing left behind" 'grep -q "titos-uninstall-" "$K/us/documents/Titos - uninstall.txt" && grep -q "ai.toml" "$K/us/documents/Titos - uninstall.txt" && ! [ -e "$K/state/titos-installer.lock" ] && ! [ -e "$K/state/titos-purge.list" ]'
purge
check "purge again: nothing to do" '[ $status = 0 ] && [ -f "$L/system/keep" ]'

# Titos (or one of its apps) running: titos.sh's loop holds its lock.
used_kindle B013050000000000
mkdir -p "$K/loop.lock"
printf 'sleep 30\n' > "$K/titos.sh"
sh "$K/titos.sh" &
LOOP=$!
echo $LOOP > "$K/loop.lock/pid"
: > "$K/us/TITOS_UNINSTALL"
purge
kill $LOOP 2> /dev/null
check "purge while Titos runs: refused, everything there, the request answered" '[ $status = 1 ] && all_there && [ -z "$DATA" ] && grep -q "is running" "$K/us/documents/Titos - uninstall.txt" && ! [ -e "$K/us/TITOS_UNINSTALL" ]'
# The Amazon UI stopped (custom mode): nothing would be left on the screen.
echo stop/waiting > "$K/gui"
purge
check "purge with the Amazon UI stopped: refused, everything there" '[ $status = 1 ] && all_there && [ -z "$DATA" ]'
rm -f "$K/gui"
# The data can't be saved (tar fails), or is saved short of a file: nothing removed.
REALTAR=$(command -v tar)
printf '#! /bin/sh\ncase " $* " in *" -cf "*) exit 1 ;; esac\nexec %s "$@"\n' "$REALTAR" > "$PBIN/tar"
chmod +x "$PBIN/tar"
export TITOS_TAR=$PBIN/tar
purge
check "purge, the data can't be saved: refused, everything there, no half file" '[ $status = 1 ] && all_there && [ -z "$(ls "$K/us" | grep titos-uninstall)" ]'
cat > "$PBIN/tar" <<- EOF
	#! /bin/sh
	# Saves all but the notes' sub-folder.
	case " \$* " in *" -cf "*) exec $REALTAR --exclude=sub "\$@" ;; esac
	exec $REALTAR "\$@"
EOF
purge
check "purge, a file missing from the saved data: refused, everything there" '[ $status = 1 ] && all_there && [ -z "$DATA" ] && grep -q "files, not" "$K/us/documents/Titos - uninstall.txt"'
unset TITOS_TAR
# The saved file cut short on its way to the drive (gzip's output): refused before it is listed.
REALGZIP=$(command -v gzip)
cat > "$PBIN/gzip" <<- EOF
	#! /bin/sh
	[ \$# = 0 ] && { $REALGZIP | head -c 150; exit 0; }
	exec $REALGZIP "\$@"
EOF
chmod +x "$PBIN/gzip"
export TITOS_GZIP=$PBIN/gzip
purge
check "purge, the saved file cut short: refused, everything there, no half file" '[ $status = 1 ] && all_there && [ -z "$DATA" ] && ! ls "$K/us" | grep -q titos-uninstall && grep -q "damaged (gzip)" "$K/us/documents/Titos - uninstall.txt"'
unset TITOS_GZIP
# No room on the drive for the data.
printf '#! /bin/sh\necho "Filesystem 1024-blocks Used Available Capacity Mounted on"\necho "fake 100 0 100 0%% /"\n' > "$PBIN/df"
chmod +x "$PBIN/df"
export TITOS_DF=$PBIN/df
purge
check "purge, no room on the drive for the data: refused, everything there" '[ $status = 1 ] && all_there && [ -z "$DATA" ] && grep -q "Not enough room" "$K/us/documents/Titos - uninstall.txt"'
unset TITOS_DF

# Tapping "Titos" in the Library with TITOS_UNINSTALL on the drive: removed, not opened. Nothing
# of anyone else's in /mnt/us/custom: the folder goes too.
: > "$K/us/TITOS_UNINSTALL"
rm -f "$K/us/custom/theirs.sh"
purge run
check "run with TITOS_UNINSTALL: /mnt/us/custom, only Titos' files in it, gone" '! [ -e "$K/us/custom" ]'
check "run with TITOS_UNINSTALL on the drive: Titos removed, the request gone" '[ $status = 0 ] && ! [ -e "$L/titos" ] && ! [ -e "$L/notes" ] && [ -n "$DATA" ] && ! [ -e "$K/us/TITOS_UNINSTALL" ]'

# Paperwhite 12, opening at startup on (the job on the root file system): only on the charger.
used_kindle G003460000000000
export TITOS_MOUNTS=$K/mounts TITOS_POWER=$K/power
echo "/dev/root / ext3 ro,relatime 0 0" > "$TITOS_MOUNTS"
cp "$WORK/bin/mntroot" "$PBIN/mntroot"
power 80 0
PATH=$PBIN:$PATH sh "$L/titos/scripts/autostart.sh" on > /dev/null 2>&1
check "Paperwhite 12, before the purge: the job installed" '[ -f "$K/upstart-titos.conf" ]'
power 10 0
mkdir "$K/us/TITOS_UNINSTALL"
purge
check "Paperwhite 12, purge with the battery low: refused, everything there, the job too, the request kept, no saved file left" '[ $status = 1 ] && [ -z "$DATA" ] && all_there && [ -f "$K/upstart-titos.conf" ] && grep -q " ro," "$TITOS_MOUNTS" && [ -d "$K/us/TITOS_UNINSTALL" ] && grep -q charger "$K/us/documents/Titos - uninstall.txt"'
power 10 1
purge
check "Paperwhite 12, purge on the charger: the job off the root file system, read-only again, Titos gone" '[ $status = 0 ] && ! [ -e "$K/upstart-titos.conf" ] && grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$L/titos" ] && ! [ -e "$K/us/TITOS_UNINSTALL" ]'
# The root file system left writable by the job's removal: nothing more is removed.
used_kindle G003460000000000
echo "/dev/root / ext3 ro,relatime 0 0" > "$TITOS_MOUNTS"
cp "$WORK/bin/mntroot" "$PBIN/mntroot"
power 80 0
PATH=$PBIN:$PATH sh "$L/titos/scripts/autostart.sh" on > /dev/null 2>&1
status=0
PATH=$PBIN:$PATH MNTROOT_STUCK=1 sh "$INSTALLER" purge > /dev/null 2>&1 || status=$?
check "Paperwhite 12, purge, mntroot ro failing: stopped, Titos kept, a restart asked for" '[ $status = 1 ] && all_there && grep -q "restart the Kindle now" "$K/us/documents/Titos - uninstall.txt"'
unset TITOS_MOUNTS TITOS_POWER

# ;kpm uninstall titos with TITOS_UNINSTALL on the drive: the same purge (without it: above).
used_kindle B013050000000000
PKGDIR=$K/us/kmc/kpm/packages/titos
mkdir -p "$PKGDIR"
tar -C "$PKGDIR" -xzf "$WORK"/site/titos_*.kpkg
: > "$K/us/TITOS_UNINSTALL"
(cd / && PATH=$PBIN:$PATH sh "$PKGDIR/uninstall.sh" > /dev/null 2>&1)
check "kpm uninstall with TITOS_UNINSTALL: Titos removed, the data saved" '! [ -e "$L/titos" ] && ! [ -e "$L/settings" ] && ls "$K"/us/titos-uninstall-*.tar.gz > /dev/null 2>&1 && ! [ -e "$K/us/documents/Titos.sh" ]'
# …and the purge refused (Titos running): kpm removes its package whatever this script says, so
# what an uninstall always did is done (no longer at startup, out of the Library), and said.
used_kindle B013050000000000
PKGDIR=$K/us/kmc/kpm/packages/titos
mkdir -p "$PKGDIR" "$K/loop.lock"
tar -C "$PKGDIR" -xzf "$WORK"/site/titos_*.kpkg
printf 'sleep 30\n' > "$K/titos.sh"
sh "$K/titos.sh" &
LOOP=$!
echo $LOOP > "$K/loop.lock/pid"
: > "$K/us/TITOS_UNINSTALL"
out=$(cd / && PATH=$PBIN:$PATH sh "$PKGDIR/uninstall.sh" 2> /dev/null)
kill $LOOP 2> /dev/null
check "kpm uninstall, the purge refused: Titos and the notes kept, no longer at startup, out of the Library" '[ -x "$L/titos/titos" ] && [ -f "$L/notes/data/a.md" ] && ! [ -e "$K/us/emergency.sh" ] && ! sh "$L/titos/scripts/autostart.sh" status > /dev/null && ! [ -e "$K/us/documents/Titos.sh" ]'
check "kpm uninstall, the purge refused: said, with the reason in the Library" 'echo "$out" | grep -q "could not be removed" && grep -q "is running" "$K/us/documents/Titos - uninstall.txt"'

# ------------------------------------------------------------------ the Voyage

used_kindle B0133H5000000000
check "Voyage: installed, opens at startup, no Paperwhite page" 'all_there && grep -q "titos-autostart.sh" "$K/us/emergency.sh" && ! [ -e "$K/us/documents/Titos - open at startup.txt" ]'
# Its folders in the ext3 store, /var/local/<app> links into it (system/kv/store.sh).
mkdir -p "$L/titos-store/.titos-install"
for d in titos settings notes; do mv "$L/$d" "$L/titos-store/$d"; ln -s "titos-store/$d" "$L/$d"; done
ln -s titos-store/.titos-install "$L/.titos-install"
# The jailbreak's emergency.sh there: the store's block, then opening at startup. Off and on again,
# the store's block stays, and opens Titos only when on.
sed -e "s|/mnt/base-us|$K/us|g" -e "s|/mnt/us|$K/us|g" -e "s|/var/local|$L|g" -e 's/^\tsetsid //' -e 's/ &$//' \
	"$ROOT/system/kv/emergency.sh" > "$K/us/emergency.sh"
mkdir -p "$K/us/titos-voyage"
echo 'exit 0' > "$K/us/titos-voyage/store.sh"
cp "$K/us/custom/titos-autostart.sh" "$K/autostart.kept"
echo "echo opened >> '$K/opened'" > "$K/us/custom/titos-autostart.sh"
boot() { rm -f "$K/opened"; PATH=$PBIN:$PATH sh "$K/us/emergency.sh" > /dev/null 2>&1 || true; }
AS=$L/titos/scripts/autostart.sh
boot
check "Voyage, open at startup on: the store's block opens Titos" 'sh "$AS" status > /dev/null && [ -s "$K/opened" ]'
sh "$AS" off > /dev/null
boot
check "Voyage, open at startup off: the store still mounted at boot, Titos not opened" '! sh "$AS" status > /dev/null && grep -q "titos-store.sh mount" "$K/us/emergency.sh" && ! [ -e "$K/opened" ]'
sh "$AS" on > /dev/null
boot
check "Voyage, open at startup on again: Titos opened" 'sh "$AS" status > /dev/null && [ -s "$K/opened" ]'
cp "$K/autostart.kept" "$K/us/custom/titos-autostart.sh"
purge
check "Voyage, purge: the store's folders emptied, not only their links; the data saved" '[ $status = 0 ] && [ -z "$(ls -A "$L/titos-store/titos")$(ls -A "$L/titos-store/settings")$(ls -A "$L/titos-store/notes")" ] && [ -L "$L/titos" ] && [ -n "$DATA" ] && tar -tzf "$DATA" | grep -qx var/local/notes/data/sub/b.md'
check "Voyage, purge: no longer opens at startup, the store's block kept, said in the Library" '! grep -q "^# >>> titos autostart" "$K/us/emergency.sh" && grep -q "titos-store.sh mount" "$K/us/emergency.sh" && grep -q titos-voyage "$K/us/documents/Titos - uninstall.txt"'
purge
check "Voyage, purge again: nothing to do" '[ $status = 0 ] && [ -L "$L/titos" ]'
unset TITOS_LOOP_LOCK

# A Voyage as it comes: 20 MB free in /var/local, no store. The installer makes it (a real ext3
# image, small); `mount` puts a folder in its place, no root here.
SBIN=$WORK/sbin
mkdir -p "$SBIN"
cat > "$SBIN/mount" <<- 'EOF2'
	#! /bin/sh
	[ -e "$FAKE/mount-fails" ] && exit 1
	for mp in "$@"; do :; done
	mkdir -p "$FAKE/fs/lost+found" && rmdir "$mp" && ln -s "$FAKE/fs" "$mp"
EOF2
printf '#! /bin/sh\nrm "$1" && mkdir "$1"\n' > "$SBIN/umount"
printf '#! /bin/sh\nfor mp in "$@"; do :; done\n[ -L "$mp" ]\n' > "$SBIN/mountpoint"
printf '#! /bin/sh\necho "$*" >> "$FAKE/lipc"\n' > "$SBIN/lipc-set-prop"
cp "$SBIN/lipc-set-prop" "$SBIN/lipc-send-event"
printf '#! /bin/sh\ntail -n 1 "$FAKE/lipc" 2> /dev/null | sed "s/.* //"\n' > "$SBIN/lipc-get-prop"
# Room: /var/local $K/room KB, the drive $K/drive KB, the store plenty.
cat > "$SBIN/df" <<- 'EOF2'
	#! /bin/sh
	for p in "$@"; do :; done
	case $p in */titos-store) r=300000 ;; */us) r=$(cat "$FAKE/drive") ;; *) r=$(cat "$FAKE/room") ;; esac
	printf 'Filesystem 1024-blocks Used Available Capacity Mounted\nfake 0 0 %s 0%% /\n' "$r"
EOF2
chmod +x "$SBIN"/*
fresh() {
	kindle B013050000000000
	L=$K/var/local
	export FAKE=$K TITOS_STORE_BIN=$SBIN TITOS_BASE_US=$K/us TITOS_STORE_MB=8 TITOS_DF=$SBIN/df TITOS_LOOP_LOCK=$K/loop.lock
	echo 5000 > "$K/room"
	echo 900000 > "$K/drive"
	printf '#!/bin/sh\necho theirs\nexit 0\n' > "$K/us/emergency.sh"
	PBIN=$K/bin
	mkdir -p "$PBIN"
	printf '#! /bin/sh\necho "lab126_gui start/running"\n' > "$PBIN/initctl"
	chmod +x "$PBIN/initctl"
	export TITOS_INITCTL=$PBIN/initctl
}
no_store() { ! [ -L "$L/titos-store" ] && ! [ -e "$L/titos" ] && ! grep -q "titos-voyage store" "$K/us/emergency.sh"; }

fresh
sh "$INSTALLER" install > /dev/null 2>&1 || true
IMG=$K/us/titos-voyage/titos.ext3
check "New Voyage: the store made (ext3, clean), Titos and its apps in it" '[ -f "$IMG" ] && e2fsck -fn "$IMG" > /dev/null 2>&1 && ! [ -e "$IMG.part" ] && [ -L "$L/titos" ] && [ -x "$K/fs/titos/titos" ] && [ -f "$K/fs/settings/settings" ] && [ -f "$K/fs/notes/notes" ]'
check "New Voyage: nothing of it in /var/local itself, nothing left behind" '[ -z "$(find "$L" -mindepth 1 -maxdepth 1 -type d)" ] && [ -z "$(ls -A "$K/fs/.titos-install")" ] && ! [ -e "$K/state/titos-store-kit" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'
check "New Voyage: mounted at each start, Titos opened, before the exit of someone else's lines" 'cmp -s "$K/us/titos-voyage/store.sh" "$ROOT/system/kv/store.sh" && sh "$L/titos/scripts/autostart.sh" status > /dev/null && [ "$(grep -c "^# >>> titos-voyage store" "$K/us/emergency.sh")" = 1 ] && [ "$(grep -n "^# <<< titos-voyage store" "$K/us/emergency.sh" | cut -d : -f 1)" -lt "$(grep -n "^exit 0" "$K/us/emergency.sh" | cut -d : -f 1)" ] && sh -n "$K/us/emergency.sh"'
check "New Voyage: the cable is no drive while the store is mounted" 'grep -q "useUsbForNetwork 1" "$K/lipc"'
cp "$K/us/emergency.sh" "$K/emergency.before"
sh "$L/titos/scripts/kindle-setup.sh" "$L/titos" > /dev/null 2>&1
check "kindle-setup.sh again (an update): emergency.sh as it was" 'cmp -s "$K/us/emergency.sh" "$K/emergency.before"'
# An older block (copied by hand) and script: this version's after an update.
sed -i 's/^.*# Only with "Open at startup".*$/	# older/' "$K/us/emergency.sh"
echo '# older' >> "$K/us/titos-voyage/store.sh"
sh "$L/titos/scripts/kindle-setup.sh" "$L/titos" > /dev/null 2>&1
check "kindle-setup.sh over an older block and store.sh: this version's, the rest untouched" '! grep -q "# older" "$K/us/emergency.sh" "$K/us/titos-voyage/store.sh" && grep -q "echo theirs" "$K/us/emergency.sh" && sh "$L/titos/scripts/autostart.sh" status > /dev/null'
# Tapped before the store is mounted: found in it, nothing downloaded.
"$SBIN/umount" "$L/titos-store"
touch "$K/fs/titos/mark"
TITOS_RELEASES=https://127.0.0.1:1/ sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Store there but not mounted: mounted, Titos found, not downloaded again" '[ -L "$L/titos-store" ] && [ -f "$L/titos/mark" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'
mkdir -p "$L/notes/data"
echo "a note" > "$L/notes/data/a.md"
purge
check "New Voyage, purge: the data saved, the store and its links gone, the cable a drive again" '[ $status = 0 ] && tar -tzf "$DATA" | grep -qx var/local/notes/data/a.md && ! [ -e "$K/us/titos-voyage" ] && [ -z "$(find "$L" -mindepth 1)" ] && tail -n 1 "$K/lipc" | grep -q "useUsbForNetwork 0" && [ "$(cat "$K/us/emergency.sh")" = "$(printf "#!/bin/sh\necho theirs\nexit 0")" ]'

# Someone else's file in the store: the store stays.
fresh
sh "$INSTALLER" install > /dev/null 2>&1 || true
echo theirs > "$K/fs/theirs"
purge
check "purge with something else in the store: Titos gone, the store kept, said" '[ $status = 0 ] && [ -f "$K/fs/theirs" ] && [ -f "$K/us/titos-voyage/titos.ext3" ] && [ -z "$(ls -A "$K/fs/titos")" ] && grep -q titos-voyage "$K/us/documents/Titos - uninstall.txt"'

fresh
echo 12000 > "$K/drive"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "New Voyage, no room on the drive for the store: refused before anything is made" 'no_store && ! [ -e "$K/us/titos-voyage" ] && grep -q "Not enough room" "$K/us/documents/Titos install - error.txt"'
fresh
: > "$K/mount-fails"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "New Voyage, the store doesn't mount: stopped, nothing at startup, the image kept" 'no_store && [ -f "$K/us/titos-voyage/titos.ext3" ] && grep -q "couldn.t be opened" "$K/us/documents/Titos install - error.txt"'
rm "$K/mount-fails"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "… tried again: installed in that image" '[ -x "$K/fs/titos/titos" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'
# Failing after the store is mounted: unmounted, the cable a drive again.
fresh
printf '#! /bin/sh\nfor p in "$@"; do :; done\ncase $p in */titos-store) echo x; echo "f 0 0 10 0%% /" ;; *) exec "%s" "$@" ;; esac\n' "$SBIN/df" > "$K/df"
chmod +x "$K/df"
TITOS_DF=$K/df sh "$INSTALLER" install > /dev/null 2>&1 || true
check "New Voyage, failing with the store mounted: unmounted, the cable a drive again" 'no_store && tail -n 1 "$K/lipc" | grep -q "useUsbForNetwork 0" && grep -q "Not enough room in Titos. storage" "$K/us/documents/Titos install - error.txt"'
# mke2fs failing: no half image that the next try would take for a whole one.
fresh
printf '#! /bin/sh\nexit 1\n' > "$SBIN/mke2fs"
chmod +x "$SBIN/mke2fs"
sh "$INSTALLER" install > /dev/null 2>&1 || true
rm "$SBIN/mke2fs"
check "New Voyage, the store can't be made: stopped, no half image" 'no_store && ! ls "$K/us/titos-voyage" | grep -q ext3 && grep -q "couldn.t be made" "$K/us/documents/Titos install - error.txt"'
unset FAKE TITOS_STORE_BIN TITOS_BASE_US TITOS_STORE_MB TITOS_DF TITOS_LOOP_LOCK

# What the purge saves from /var/local: what Settings' backup saves from there.
sed -n '/^# SAVED-BEGIN/,/^# SAVED-END/p' "$INSTALLER" | sed -e '/^#/d' -e 's/^SAVED="//' -e 's/"$//' | sort > "$WORK/saved.installer"
sed -n 's|^ *"/var/local/\([^"]*\)",.*|\1|p' "$ROOT/apps/settings/src/backup.rs" | sort > "$WORK/saved.settings"
check "purge saves what Settings' backup saves from /var/local" '[ -s "$WORK/saved.settings" ] && cmp -s "$WORK/saved.installer" "$WORK/saved.settings"'

[ $FAILED = 0 ] && echo "All passed." || { echo "Some failed."; exit 1; }
