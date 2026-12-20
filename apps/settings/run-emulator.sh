#! /bin/sh
# Run Settings on the PC (SDL2), emulating a Kindle Oasis 3 with a fake device.
# Titos' settings are a copy, in ./settings-data/titos.toml (an old Settings.toml there
# is migrated when Settings starts).
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
exec cargo run --features emulator --bin settings-emulator "$@"
