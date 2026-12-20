#! /bin/sh
# Run the file manager on the PC (SDL2), emulating a Kindle Oasis 3. It browses
# ./emulator-data/home (made with sample files the first time: tools/sample-home.py);
# its preferences are kept in ./emulator-data.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
cargo build --features emulator --bin file-manager-emulator || exit 1
mkdir -p emulator-data
[ -d emulator-data/home ] || python3 -I tools/sample-home.py emulator-data/home || exit 1
cd emulator-data || exit 1
[ -e fonts ] || ln -s ../fonts fonts
exec ../../../target/debug/file-manager-emulator "$@"
