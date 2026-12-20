# Titos – notice

Titos is a fork of [Plato](https://github.com/baskerville/plato)
(Copyright (C) 2017 Bastien Dejean), licensed under the GNU AGPL v3 (see `LICENSE-AGPLv3`).
Titos is not affiliated with or endorsed by the Plato project.

Forked from upstream commit `7da89f2` (2026-03-30, after Plato 0.9.45).
Since 2026-12-03, the Titos contributors have made these changes (see `git log upstream/master..titos` for the details):

- Renamed the crates and the binary (`plato` → `titos`, `plato-core` → `titos-core`).
- Added Kindle Oasis 3 support: Zelda EPDC framebuffer (`framebuffer/kindle.rs`, `framebuffer/mxcfb_sys.rs`),
  input discovery, accelerometer and powerd events (`kindle.rs`, `input.rs`), frontlight (`frontlight/kindle.rs`),
  battery (`battery/kindle.rs`), and glue code (`crates/titos/src/app.rs`).
- Reduced the program to EPUB reading on the Kindle only:
  - removed the PDF, DjVu, CBZ, XPS, FB2, MOBI and TXT support, and MuPDF and DjVuLibre;
  - images and SVG icons are decoded with the `image` and `resvg` crates (`document/image.rs`);
  - fallback fonts are loaded from `fonts/fallback/` instead of libmupdf (`font/mod.rs`); they are
    MuPDF's copies of the Noto fonts (SIL Open Font License 1.1) and Droid Sans Fallback (Apache 2.0),
    kept in `assets/fonts/fallback/` (`tools/fetch-fallback-fonts.sh` copies them again);
  - removed the Kobo devices and their hardware code, the dictionary, calculator, sketch,
    touch events and rotation values applications, the importer and the article fetcher.
- Changed the default storage paths and libraries to the Kindle ones (`settings/mod.rs`).
- Replaced the Kobo packaging with Kindle packaging (`contrib/`, `scripts/`, `build.sh`, `dist.sh`).

If you distribute Titos binaries, you must also provide the corresponding source code.
