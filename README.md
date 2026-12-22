# Titos

I wanted my Kindle to feel like *mine*: open straight into the book I'm reading, let me
pick the font and the margins I like, and keep a few small tools around without going through
Amazon's home screen every time. So I jailbroke it and started building my own. That turned into
Titos.

It has its own EPUB engine, its own interface, and the bits that make it work on a Kindle: the
page turn buttons, the frontlight, the screen refresh, sleep. Next to the reader there
are a few small apps built on the same code.

**This repository is Titos for the Kindle Voyage**, and only that: its releases and its installer are
for the Voyage. It shares its code with
[titoetoet/titos](https://github.com/titoetoet/titos), the Titos of the newer Kindles.

![Three home screens: Wibu, Dashboard, Classic](docs/screenshots/homes.png)

There are three home screens to pick from in Settings. Wibu is the cosy one with the drawings,
Dashboard puts everything on one page, Classic is a plain library with a side rail. They're built
from the same pieces, so they all know what you're reading and how far along you are.

## Reading

<p>
  <img src="docs/screenshots/reader.png" width="32%" alt="A page of Moby Dick with the reader's bars shown">
  <img src="docs/screenshots/selection.png" width="32%" alt="A word selected, with the selection bar">
  <img src="docs/screenshots/display.png" width="32%" alt="The Display sheet: typeface, size, weight">
</p>

As on a Kindle, a tap anywhere on the page turns it (the left quarter goes back), a tap at the top
shows the bars, a swipe or a page button turns the page too. Hold a word to select
it, then tap further on to stretch the selection, like on a computer. From there: look it up in a
dictionary, highlight it, write a note, copy it, or send it to Notes. Typeface, size, weight,
margins and line spacing are in the Display sheet, per book or as the default.

## Library and apps

<p>
  <img src="docs/screenshots/library.png" width="32%" alt="The library, as a grid of covers">
  <img src="docs/screenshots/apps.png" width="32%" alt="The Applications sheet">
  <img src="docs/screenshots/home-wibu.png" width="32%" alt="The Wibu home screen">
</p>

The apps: Notes, Calendar, Flashcards, Sudoku, Calculator, Audiobooks (over Bluetooth), a file
manager, Wi-Fi transfer, and Settings for the whole thing. You can still go back to the Amazon UI
from the Applications sheet whenever you want.

## The little apps

<p>
  <img src="docs/screenshots/app-notes.png" width="32%" alt="Notes, a note typed in Vietnamese">
  <img src="docs/screenshots/app-calendar.png" width="32%" alt="Calendar, with the lunar date beside the day">
  <img src="docs/screenshots/app-flashcards.png" width="32%" alt="Flashcards, an English word and its Vietnamese meaning">
</p>
<p>
  <img src="docs/screenshots/app-sudoku.png" width="32%" alt="Sudoku, a medium puzzle">
  <img src="docs/screenshots/app-calculator.png" width="32%" alt="Calculator, with its history">
  <img src="docs/screenshots/app-settings.png" width="32%" alt="Settings: battery, storage and the groups">
</p>

None of them are big, they're just things that are nice to have on the same device as the
books. Notes has a Vietnamese keyboard (Telex) built in. The calendar shows the lunar date next to
each day. Flashcards are plain `.tsv` files, front and back, good for the words you look up while
reading. Sudoku is for when you've finished a book and aren't ready to start the next one.

*The screenshots come from the emulator on my PC, with public-domain books from
[Project Gutenberg](https://www.gutenberg.org/). On the Kindle it looks the same, just in e-ink.*

## Before you try it

- It's for the Kindle Voyage (firmware 5.13.6), jailbroken ([docs/kv/PORT.md](docs/kv/PORT.md)). On
  any other Kindle the installer stops and changes nothing.
- The Voyage's system storage (`/var/local`, 63 MB) is too small for Titos, which lives in an ext3
  image on the drive instead (`titos-voyage/`, 320 MB, made by the installer: don't delete it).
  While it's in use, the USB cable charges the Kindle but doesn't show it as a drive: books go over
  with Wi-Fi Transfer. The installer has only been tested on a PC so far, not yet on a new Voyage.
- To install it on the Kindle, type in the home screen's search bar, one line at a time:
  `;kpm add-repo titoetoet.github.io/titos-voyage/kpm.json`, `;kpm update`, `;kpm install titos`. It
  installs by itself and opens each time the Kindle starts (Settings → This Kindle → Open at startup).
  **Titos** is in the Library too (https://titoetoet.github.io/titos-voyage/,
  [docs/titos/INSTALL.md](docs/titos/INSTALL.md)).
- It's a personal project. I use it every day, but things still break now and then.
- Builds are on the [Releases](https://github.com/titoetoet/titos-voyage/releases) page. Once Titos is on
  the Kindle, it updates itself from there (Settings → This Kindle → Software update), and you
  can go back to the previous version if a new one misbehaves.
- Building it yourself: see [docs/titos/KINDLE.md](docs/titos/KINDLE.md). How to use it:
  [docs/titos/MANUAL.md](docs/titos/MANUAL.md).

## For people reading the code

| Folder | What |
|---|---|
| `crates/` | shared code: `core` (being split into graphics, document, platform, ui), `emulator` |
| `apps/` | `home` (the `titos` binary: Home, Library, Feeds, Reader) and the apps |
| `system/` | what runs on the Kindle: `titos.sh`, launchers, custom mode, USB/SSH scripts |
| `deploy/` | build and install scripts (`app-dist.sh`, `app-deploy.sh`, `kindle-install.sh`) |
| `assets/` | fonts, icons, CSS, keyboard layouts (+ hyphenation and resources, downloaded) |
| `tools/` | `tap`, image generators, tests |
| `docs/` | plans and notes; `docs/titos/` is Titos' own documentation |

Tasks run through `mise` (`mise tasks`): `mise run titos:emulator` opens it on your PC,
`MISE_ENV=kv mise run titos:deploy` sends it to the Voyage over SSH. One Cargo workspace for everything:
`cargo test --workspace`.

## License

AGPL-3.0 (`LICENSE-AGPLv3`, `NOTICE.md`).
