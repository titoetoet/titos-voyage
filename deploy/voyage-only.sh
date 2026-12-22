#! /bin/sh
# This repository releases Titos for the Kindle Voyage alone: refuses to go on with the build
# target of another Kindle (mise.toml's default is the Oasis 3's). Building and deploying for
# another one still works, a release doesn't.
case $KINDLE_TARGET in
	*gnueabi) ;;
	*) echo "Releases here are for the Voyage only: MISE_ENV=kv mise run titos:release." >&2; exit 1 ;;
esac
