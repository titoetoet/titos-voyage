#! /bin/sh
# Host test of the installer (system/install/installer.sh, inside the built Titos.sh) and of
# scripts/autostart.sh, without a Kindle: a fake release served over HTTP on 127.0.0.1, and
# /var/local, /mnt/us, /proc/usid moved into a temporary folder (installer.sh's TITOS_*).
#   tools/test-installer.sh        (mise run installer:test)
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
	"$ROOT/system/scripts/autostart.sh" "$ROOT/system/scripts/kindle-model.sh" \
	"$ROOT/system/scripts/install-update.sh" "$ROOT/system/scripts/rollback.sh" "$PKGSRC/titos/scripts/"
mkdir -p "$PKGSRC/titos/scripts/kindle/progress"
cp "$ROOT/system/custom-mode.sh" "$ROOT/system/kaf-holder.lua" "$ROOT/system/progress.sh" "$ROOT/system/kpm-app.sh" \
	"$ROOT/system/upstart/titos.conf" "$PKGSRC/titos/scripts/kindle/"
cp "$ROOT/system/progress/layout.sh" "$PKGSRC/titos/scripts/kindle/progress/"
cp "$ROOT/system/emergency.sh" "$PKGSRC/titos/scripts/kindle/titos-autostart.sh"
cp "$ROOT/system/applications/titos.sh" "$PKGSRC/titos/scripts/kindle/titos-launcher.sh"
# Big files (the store's): Titos' binary, a font, and the apps' binary, the same file in two
# folders (a hard link in the package, as deploy/release-link.py leaves it, with package.list).
head -c 200000 /dev/urandom >> "$PKGSRC/titos/titos"
mkdir -p "$PKGSRC/titos/fonts" "$PKGSRC/titos/libs" "$PKGSRC/notes"
head -c 150000 /dev/urandom > "$PKGSRC/titos/fonts/Font A.ttf"
head -c 100000 /dev/urandom > "$PKGSRC/titos/libs/libz.so.1"
head -c 300000 /dev/urandom >> "$PKGSRC/settings/settings"
chmod +x "$PKGSRC/settings/settings"
cp -p "$PKGSRC/settings/settings" "$PKGSRC/notes/notes"
echo same > "$PKGSRC/settings/LICENSE"
echo same > "$PKGSRC/notes/LICENSE"
python3 -I "$ROOT/deploy/release-link.py" "$PKGSRC" > /dev/null
tar -C "$PKGSRC" -czf "$REL/titos-0.9.0-b4242-oasis2.tar.gz" titos notes settings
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
	      "url": "titos-0.9.0-b4242-oasis2.tar.gz",
	      "size": $SIZE,
	      "sha256": "$1",
	      "minisig": "titos-0.9.0-b4242-oasis2.tar.gz.minisig",
	      "unpacked": 900
	    }
	  }
	}
	EOF
}
manifest "$SHA"

PORT=$(python3 -I -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
python3 -I -m http.server "$PORT" --bind 127.0.0.1 --directory "$REL" > /dev/null 2>&1 &
SERVER=$!
i=0
until curl -fs -o /dev/null "http://127.0.0.1:$PORT/latest.json"; do
	i=$((i + 1)); [ $i -lt 50 ] || { echo "The test server didn't start." >&2; exit 1; }; sleep 0.1
done

# One Kindle: /var/local, /mnt/us, /proc/usid. $1: a serial number.
kindle() {
	K=$WORK/kindle
	rm -rf "$K"
	mkdir -p "$K/local" "$K/us/documents" "$K/state" "$K/lib"
	echo "$1" > "$K/usid"
	export TITOS_RELEASES="http://127.0.0.1:$PORT/" TITOS_LOCAL=$K/local TITOS_USERSTORE=$K/us TITOS_USID=$K/usid TITOS_LIB=$K/lib \
		TITOS_STATE=$K/state TITOS_HANDOFF_FILE=$K/handoff.json TITOS_QUIET=1 TITOS_NO_START=1 \
		TITOS_EMERGENCY=$K/us/emergency.sh TITOS_AUTOSTART=$K/us/custom/titos-autostart.sh TITOS_UPSTART=$K/upstart-titos.conf
}

# ------------------------------------------------------------------ install

V=B013000000000000
kindle $V
sh "$INSTALLER" install > /dev/null 2>&1 || true
ST=$K/us/.titos-store
check "Voyage: Titos installed" '[ -x "$K/local/titos/titos" ] && [ -f "$K/local/titos/VERSION" ]'
check "Voyage: the apps beside it" '[ -x "$K/local/settings/settings" ] && [ -x "$K/local/notes/notes" ]'
check "Voyage: the big files are links to the store on the drive" '[ -L "$K/local/titos/titos" ] && [ -L "$K/local/titos/fonts/Font A.ttf" ] && [ -L "$K/local/settings/settings" ] && case $(readlink "$K/local/titos/titos") in "$ST"/*/titos/titos) true ;; *) false ;; esac'
check "Voyage: scripts, libraries and small files are in /var/local itself" '! [ -L "$K/local/titos/titos.sh" ] && ! [ -L "$K/local/titos/scripts/kindle-install.sh" ] && ! [ -L "$K/local/titos/libs/libz.so.1" ] && ! [ -L "$K/local/titos/VERSION" ] && [ -z "$(find "$K/local/titos/scripts" -type l)" ]'
check "Voyage: what they hold is the package's" 'cmp -s "$K/local/titos/titos" "$PKGSRC/titos/titos" && cmp -s "$K/local/titos/fonts/Font A.ttf" "$PKGSRC/titos/fonts/Font A.ttf" && cmp -s "$K/local/notes/notes" "$PKGSRC/notes/notes" && cmp -s "$K/local/titos/libs/libz.so.1" "$PKGSRC/titos/libs/libz.so.1" && cmp -s "$K/local/notes/LICENSE" "$PKGSRC/notes/LICENSE"'
check "Voyage: the apps' binary is in the store once" '[ "$(readlink "$K/local/settings/settings")" = "$(readlink "$K/local/notes/notes")" ] && [ "$(find "$ST" -type f -size +250k | wc -l)" = 1 ]'
check "Voyage: one store, /var/local small" '[ "$(ls "$ST" | wc -l)" = 1 ] && [ "$(du -sk "$K/local" | cut -f 1)" -lt 600 ]'
check "Voyage: /mnt/us/custom set up" '[ -f "$K/us/custom/custom-mode.sh" ] && [ -f "$K/us/custom/titos-autostart.sh" ] && [ -f "$K/us/custom/progress/layout.sh" ]'
check "Voyage: opens at startup, nothing asked" 'grep -q "titos-autostart.sh" "$K/us/emergency.sh" && ! [ -e "$K/local/titos/.welcome" ] && ! [ -e "$K/handoff.json" ]'
check "Voyage: nothing left behind" '! [ -e "$K/local/.titos-install" ] && ! [ -e "$K/us/.titos-install" ] && ! [ -e "$K/state/titos-installer.lock" ] && ! [ -e "$K/state/titos-install-kit" ]'
check "Voyage: no error in the Library" '! [ -e "$K/us/documents/Titos install - error.txt" ]'

# Again (the Library indexed Titos.sh again): nothing downloaded, nothing changed.
touch "$K/local/titos/mark"
kill -STOP $SERVER
TITOS_QUIET=1 sh "$INSTALLER" install > /dev/null 2>&1
kill -CONT $SERVER
check "Installed already: left as it is" '[ -f "$K/local/titos/mark" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'

# An update (scripts/install-update.sh, as titos.sh runs it): a new store, the old one kept for
# .prev, then gone with it; rollback.sh in between.
echo "0.9.1 4243 abc1235" > "$PKGSRC/titos/VERSION"
head -c 1000 /dev/urandom >> "$PKGSRC/titos/titos"
python3 -I "$ROOT/deploy/release-link.py" "$PKGSRC" > /dev/null
tar -C "$PKGSRC" -czf "$WORK/update.tar.gz" titos notes settings
OLD_STORE=$(ls "$ST")
update() { KINDLE_INSTALL_STORE=$ST sh "$K/local/titos/scripts/install-update.sh" "$K/local/titos" "$WORK/update.tar.gz" 900 > "$WORK/update.log" 2>&1; }
update || cat "$WORK/update.log"
check "Update: the new version, from a new store" 'grep -q 4243 "$K/local/titos/VERSION" && cmp -s "$K/local/titos/titos" "$PKGSRC/titos/titos" && [ "$(readlink "$K/local/titos/titos")" != "$ST/$OLD_STORE/titos/titos" ]'
check "Update: the old version kept, its store too" '[ -L "$K/local/titos/.prev/titos" ] && [ -d "$ST/$OLD_STORE" ] && [ "$(ls "$ST" | wc -l)" = 2 ]'
KINDLE_INSTALL_STORE=$ST sh "$K/local/titos/scripts/rollback.sh" "$K/local/titos" > "$WORK/rollback.log" 2>&1 || cat "$WORK/rollback.log"
check "Rollback: the old version again, whole" 'grep -q 4242 "$K/local/titos/VERSION" && [ "$(readlink "$K/local/titos/titos")" = "$ST/$OLD_STORE/titos/titos" ] && [ -x "$K/local/notes/notes" ]'
update || cat "$WORK/update.log"
update || cat "$WORK/update.log"
check "Updated twice more: two stores, the first one gone" '[ "$(ls "$ST" | wc -l)" = 2 ] && ! [ -d "$ST/$OLD_STORE" ] && grep -q 4243 "$K/local/titos/VERSION" && [ -x "$K/local/titos/titos" ]'
check "Update: nothing left in the way" '! [ -e "$K/local/titos/.update-stage" ] && ! [ -e "$K/local/titos/.update-installing" ]'
# A package cut short: nothing changes, no store left.
head -c 20000 "$WORK/update.tar.gz" > "$WORK/short.tar.gz"
before=$(readlink "$K/local/titos/titos")
KINDLE_INSTALL_STORE=$ST sh "$K/local/titos/scripts/install-update.sh" "$K/local/titos" "$WORK/short.tar.gz" 900 > /dev/null 2>&1 || true
check "A cut package: Titos as it was, its store not kept" '[ "$(readlink "$K/local/titos/titos")" = "$before" ] && [ -x "$K/local/titos/titos" ] && [ "$(ls "$ST" | wc -l)" -le 2 ]'

# From the computer (mise run titos:deploy): tar on stdin, into the store as well.
mkdir -p "$WORK/dist/fonts"
head -c 120000 /dev/urandom > "$WORK/dist/titos"
echo new > "$WORK/dist/titos.sh"
head -c 90000 /dev/urandom > "$WORK/dist/fonts/B.ttf"
tar -C "$WORK/dist" -cf - . | KINDLE_INSTALL_STORE=$ST KINDLE_INSTALL_ROOT=$K/local sh "$ROOT/deploy/kindle-install.sh" "$K/local/titos" titos-not-running apps > "$WORK/deploy.log" 2>&1 || cat "$WORK/deploy.log"
check "Deploy from the computer: big files in the store, the rest in place" '[ -L "$K/local/titos/titos" ] && cmp -s "$K/local/titos/titos" "$WORK/dist/titos" && [ -L "$K/local/titos/fonts/B.ttf" ] && ! [ -L "$K/local/titos/titos.sh" ] && [ "$(cat "$K/local/titos/titos.sh")" = new ] && ! [ -e "$K/local/titos/.deploy-stage" ]'
check "Deploy from the computer: the apps untouched, the stores in use kept" '[ -x "$K/local/notes/notes" ] && [ "$(ls "$ST" | wc -l)" = 2 ]'

kindle B0D4000000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Paperwhite 2 (old serial, B0D4…): refused" '! [ -e "$K/local/titos" ] && grep -q "isn.t a Kindle Voyage" "$K/us/documents/Titos install - error.txt"'

kindle G000WP0000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Oasis 3: refused (it has its own Titos)" '! [ -e "$K/local/titos" ] && grep -q "isn.t a Kindle Voyage" "$K/us/documents/Titos install - error.txt"'

# A Voyage never takes the hard-float package (not built for its Cortex-A9): refused on a
# hard-float firmware (there is none for it).
kindle B0133H5000000000
: > "$K/lib/ld-linux-armhf.so.3"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Voyage on a hard-float firmware: refused" '! [ -e "$K/local/titos" ] && grep -q "isn.t a Kindle Voyage" "$K/us/documents/Titos install - error.txt"'

kindle B0000000000000000
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Another Kindle: refused, nothing installed" '! [ -e "$K/local/titos" ] && grep -q "isn.t a Kindle Voyage" "$K/us/documents/Titos install - error.txt"'

manifest 0000000000000000000000000000000000000000000000000000000000000000
kindle $V
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Damaged download: refused, nothing installed" '! [ -e "$K/local/titos" ] && ! [ -e "$K/local/settings" ] && [ -z "$(ls "$K/us/.titos-store" 2> /dev/null)" ] && grep -q "damaged" "$K/us/documents/Titos install - error.txt"'
manifest "$SHA"
sh "$INSTALLER" install > /dev/null 2>&1 || true
check "Tried again: installed, the error gone" '[ -x "$K/local/titos/titos" ] && ! [ -e "$K/us/documents/Titos install - error.txt" ]'

# ------------------------------------------------------------------ autostart.sh

AS=$K/local/titos/scripts/autostart.sh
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
FLAG=$K/local/titos/autostart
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
EOF2
chmod +x "$WORK/bin/mntroot"
export TITOS_MOUNTS=$K/mounts
echo "/dev/root / ext3 ro,relatime 0 0" > "$TITOS_MOUNTS"
PATH=$WORK/bin:$PATH sh "$AS" on > /dev/null 2>&1
check "Paperwhite 12, mntroot: job installed, / read-only again" '[ -f "$K/upstart-titos.conf" ] && grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$K/local/titos/rootfs-writable" ]'
rm -f "$K/upstart-titos.conf"
status=0
PATH=$WORK/bin:$PATH MNTROOT_STUCK=1 sh "$AS" on > /dev/null 2>&1 || status=$?
check "Paperwhite 12, mntroot ro failing: exit status 1, said in info.log and rootfs-writable" '[ $status = 1 ] && [ -f "$K/local/titos/rootfs-writable" ] && grep -q "STILL WRITABLE" "$K/local/titos/info.log"'
PATH=$WORK/bin:$PATH sh "$AS" purge > /dev/null 2>&1
check "Paperwhite 12, mntroot working again: read-only, the warning gone" 'grep -q " ro," "$TITOS_MOUNTS" && ! [ -e "$K/local/titos/rootfs-writable" ]'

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
unset TITOS_MOUNTS
echo G000WP0000000000 > "$K/usid"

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
check "Titos.sh deleted from the Library: no longer opens at startup" '! sh "$AS" status > /dev/null && [ -x "$K/local/titos/titos" ]'

# ------------------------------------------------------------------ the KPM package (;kpm install titos)

check "kpm.json: the package titos, its artifact beside it" 'python3 -I -c "import json,sys,os; m=json.load(open(sys.argv[1])); a=m[\"packages\"][\"titos\"][\"artifacts\"][0]; sys.exit(not (m[\"manifest_version\"] == 2 and os.path.exists(os.path.join(os.path.dirname(sys.argv[1]), a[\"url\"])) and \"kindlehf\" in a[\"supported_platforms\"]))" "$WORK/site/kpm.json"'
kindle $V
PKGDIR=$K/us/kmc/kpm/packages/titos
mkdir -p "$PKGDIR"
tar -C "$PKGDIR" -xzf "$WORK"/site/titos_*.kpkg
check "The package: manifest, hooks and Titos.sh" '[ -f "$PKGDIR/manifest.json" ] && [ -f "$PKGDIR/install.sh" ] && [ -f "$PKGDIR/launch.sh" ] && [ -f "$PKGDIR/uninstall.sh" ] && cmp -s "$PKGDIR/Titos.sh" "$WORK/site/Titos.sh"'
# As kpm runs it: from the package's folder. The installer goes on in the background.
(cd "$PKGDIR" && sh install.sh > /dev/null)
i=0
while [ $i -lt 100 ] && ! { [ -x "$K/local/titos/titos" ] && ! [ -e "$K/state/titos-installer.lock" ]; }; do sleep 0.2; i=$((i + 1)); done
check "kpm install: Titos in the Library" 'cmp -s "$K/us/documents/Titos.sh" "$WORK/site/Titos.sh"'
check "kpm install: Titos installed in the background" '[ -x "$K/local/titos/titos" ] && [ -f "$K/local/settings/settings" ]'
check "kpm install: no local kpm package of the same id over it" '! [ -e "$K/us/Applications/Titos/titos.sh" ]'
sh "$K/local/titos/scripts/autostart.sh" on > /dev/null
(cd / && sh "$PKGDIR/uninstall.sh")
check "kpm uninstall: out of the Library, no longer at startup, Titos kept" '! [ -e "$K/us/documents/Titos.sh" ] && ! sh "$K/local/titos/scripts/autostart.sh" status > /dev/null && [ -x "$K/local/titos/titos" ]'

[ $FAILED = 0 ] && echo "All passed." || { echo "Some failed."; exit 1; }
