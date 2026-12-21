#! /bin/sh
# Build Titos' KPM repository and its page (docs/titos/INSTALL.md) into target/site/ (or $1),
# published to GitHub Pages by .github/workflows/pages.yml (`mise run installer:build` to look):
#   kpm.json        the repository: ;kpm add-repo titoetoet.github.io/titos-voyage/kpm.json
#   titos_….kpkg    the package "titos" (system/install/kpm/ and Titos.sh): ;kpm install titos
#   Titos.sh        the Library entry and installer, also for a copy over USB
#   index.html      how to install, for people
#
# Titos.sh is system/install/Titos.sh with the icon (system/install/icon.png, as a data: URI:
# sh_integration reads it from the header) and system/install/installer.sh put in. The package's
# version is 1.0.<commits that changed the installer>: ;kpm upgrade brings each new one.
#   TITOS_SITE_VERSION   the line under the title (default: the latest release, if it's reachable)
set -e
ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT=${1:-$ROOT/target/site}
SRC=$ROOT/system/install

grep -qx 'TITOS_INSTALLER_EOF' "$SRC/installer.sh" && { echo "installer.sh has the here-document's end line." >&2; exit 1; }
sh -n "$SRC/installer.sh"

rm -rf "$OUT"
mkdir -p "$OUT"
ICON="data:image/png;base64,$(base64 -w 0 "$SRC/icon.png")"
python3 -I - "$SRC/Titos.sh" "$SRC/installer.sh" "$ICON" "$OUT/Titos.sh" <<'EOF'
import sys
template, installer, icon, out = sys.argv[1:]
text = open(template).read()
body = open(installer).read().rstrip("\n")
assert text.count("@ICON@") == 1 and text.count("@INSTALLER@") == 1
text = text.replace("@ICON@", icon).replace("@INSTALLER@", body)
# sh_integration reads the header from the first six lines.
head = text.split("\n")[:6]
assert head[1] == "# Name: Titos" and head[3].startswith("# Icon: data:image/png;base64,") and head[4] == "# UseHooks", head
open(out, "w", newline="\n").write(text)
EOF
sh -n "$OUT/Titos.sh"

VERSION=$TITOS_SITE_VERSION
if [ -z "$VERSION" ]; then
	M=$(curl -fsSL --max-time 20 https://github.com/titoetoet/titos-voyage/releases/latest/download/latest.json 2> /dev/null) || M=
	if [ -n "$M" ]; then
		VERSION=$(printf '%s' "$M" | python3 -I -c 'import json,sys; m=json.load(sys.stdin); print("Version %s (build %s): %s" % (m["version"], m["build"], m.get("notes", "")))') || VERSION=
	fi
fi
python3 -I - "$SRC/index.html" "$VERSION" "$OUT/index.html" <<'EOF'
import html, sys
src, version, out = sys.argv[1:]
open(out, "w").write(open(src).read().replace("@VERSION@", html.escape(version) or "The latest release"))
EOF
cp "$SRC/icon.png" "$OUT/icon.png"

# The KPM package and repository (KindleModding/KPM: kpm-helper.py's formats, manifest v2).
PATCH=$(git -C "$ROOT" rev-list --count HEAD -- system/install deploy/installer-build.sh 2> /dev/null) || PATCH=0
PKG=$OUT/pkg
mkdir -p "$PKG"
cp "$SRC/kpm/install.sh" "$SRC/kpm/launch.sh" "$SRC/kpm/uninstall.sh" "$OUT/Titos.sh" "$PKG/"
for f in "$PKG"/*.sh; do sh -n "$f"; done
python3 -I - "$PKG" "$OUT" "$PATCH" <<'EOF'
import json, os, sys, tarfile
pkg, out, patch = sys.argv[1], sys.argv[2], int(sys.argv[3] or 0)
version = [1, 0, patch]
# Shell only: every jailbroken Kindle KPM runs on; the installer itself refuses other models.
platforms = ["kindlehf", "kindlepw2"]
info = {"name": "Titos", "author": "titoetoet",
        "description": "A reader and small apps for the Kindle Oasis 3 (also Oasis 2, Paperwhite 12). Installs the latest Titos and adds Titos to the Library."}
with open(os.path.join(pkg, "manifest.json"), "w") as f:
    json.dump({"manifest_version": 2, "id": "titos", **info, "version": version,
               "dependencies": [], "supported_platforms": platforms}, f, indent=2)
name = "titos_%d.%d.%d_%s.kpkg" % (*version, "-".join(platforms))
with tarfile.open(os.path.join(out, name), "w:gz", compresslevel=9) as t:
    for item in sorted(os.listdir(pkg)):
        ti = t.gettarinfo(os.path.join(pkg, item), arcname=item)
        ti.uid = ti.gid = 0
        ti.uname = ti.gname = "root"
        ti.mode = 0o755 if item.endswith(".sh") else 0o644
        with open(os.path.join(pkg, item), "rb") as f:
            t.addfile(ti, f)
repo = {"manifest_version": 2, "id": "titos", "name": "Titos",
        "description": "Titos, a reader for jailbroken Kindles (github.com/titoetoet/titos-voyage)",
        "packages": {"titos": {"artifacts": [{"url": name, "version": version, "dependencies": [],
                                              "supported_platforms": platforms}], **info}}}
with open(os.path.join(out, "kpm.json"), "w") as f:
    json.dump(repo, f, indent=2)
    f.write("\n")
EOF
rm -rf "$PKG"
# GitHub Pages: no Jekyll.
: > "$OUT/.nojekyll"
ls -l "$OUT"
