#! /bin/sh
# A Titos release on the computer, in one go (mise run titos:release, after titos:gate, titos:dist
# and apps:dist): check that this is origin/main, package it, sign it. The result, in
# target/titos-release/, is what `mise run titos:publish` uploads. CI runs the same steps in two
# jobs (.github/workflows/release.yml). For the Voyage only: MISE_ENV=kv mise run titos:release,
# then titos:publish.
#
#   TITOS_SIGN_KEY, TITOS_RELEASE_NOTES, _CHANNEL   see titos-sign.sh
#   TITOS_RELEASE_DIST, _APPS                       see titos-package.sh
#   TITOS_RELEASE_OUT                               another folder than target/titos-release/
#   TITOS_RELEASE_DIRTY=1   allow uncommitted changes and a HEAD that isn't origin/main (for
#                           trying it out: titos-publish.sh won't put that package on GitHub)
set -e
DEPLOY=$(cd "$(dirname "$0")" && pwd)
# Said now, not after packaging.
[ -f "$TITOS_SIGN_KEY" ] || { echo "TITOS_SIGN_KEY: no minisign secret key at '$TITOS_SIGN_KEY'." >&2; exit 1; }
"$DEPLOY/voyage-only.sh"
"$DEPLOY/release-guard.sh"
"$DEPLOY/titos-package.sh"
"$DEPLOY/titos-sign.sh"
