#! /bin/sh
# Run Wi-Fi Transfer on the PC (SDL2), emulating a Kindle Oasis 3. Files go below
# ./emulator-data/home, the destination is kept in ./emulator-data, and the page is
# at http://localhost:8080.
cd "$(dirname "$0")" || exit 1
[ -e fonts ] || ln -s ../../assets/fonts fonts
cargo build --features emulator --bin wifi-transfer-emulator || exit 1
mkdir -p emulator-data
cd emulator-data || exit 1
[ -e fonts ] || ln -s ../fonts fonts
exec ../../../target/debug/wifi-transfer-emulator "$@"
