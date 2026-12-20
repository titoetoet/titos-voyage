#!/usr/bin/env python3
"""Smoke test of Notes in its emulator, headless: what a person would try first.

Run it before a deploy (`mise run notes:smoke`, a dependency of `notes:deploy`): it builds the
emulator, makes a run directory of its own in a temporary folder (a few notes, nothing of the
user's) and checks:

  1. the notes show as cards, and a tap on a card opens it;
  2. a new note: typed with Telex, saved by Done (✓) as a Markdown file;
  3. a held word is selected (drawn black) and its menu shows when the finger lifts;
     Copy, then Paste at the end of the text; Undo takes the paste back, Redo puts it again;
  4. turned to landscape, the cards are in three columns, and back in portrait in two;
  5. the trash: a note moved there from its view, after the question.

Screenshots are kept in the run directory, printed at the end, for a look when a check fails.
"""

import glob
import os
import shutil
import subprocess
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from importlib import import_module

smoke = import_module("titos-smoke")
read_png, dark_share = smoke.read_png, smoke.dark_share

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EMULATOR = os.path.join(ROOT, "target", "debug", "notes-emulator")

# On the Oasis 3's 1264×1680 screen, portrait.
NEW = (1100, 135)               # the list's +
DONE = (1195, 135)              # the editor's ✓
TRASH = (1194, 140)             # the viewer's trash
MOVE = (1010, 1035)             # the question's Move
FIRST_CARD = (300, 420)
CARDS_LEFT = (40, 330, 620, 600)
TEXT_LINE = (0, 320, 1264, 362)     # the note's first line of text, under the title
WORD = (280, 340)               # "bread", in "Buy milk and bread today"
WORD_BOX = (255, 322, 340, 358)
BELOW_TEXT = (600, 800)
UNDO, REDO = (1037, 1148), (1172, 1148)
# The selection's menu, under the line: its first and second item.
MENU_FIRST_Y, MENU_SECOND_Y = 427, 531
# Landscape (1680×1264): the third column of cards.
THIRD_COLUMN = (1130, 330, 1640, 600)


def run(run_dir, script):
    env = dict(os.environ, SDL_VIDEODRIVER="offscreen", NOTES_SCRIPT=script + "; quit")
    out = subprocess.run([EMULATOR], cwd=run_dir, env=env, capture_output=True, text=True, timeout=180)
    return out.stdout + out.stderr


def notes_with(run_dir, text):
    found = []
    for path in glob.glob(os.path.join(run_dir, "notes-data", "*.md")):
        if text in open(path, encoding="utf-8").read():
            found.append(path)
    return found


def main():
    print("Building the emulator…")
    subprocess.run(["cargo", "build", "-q", "-p", "notes", "--features", "emulator", "--bin", "notes-emulator"],
                   cwd=ROOT, check=True)
    run_dir = tempfile.mkdtemp(prefix="notes-smoke-")
    for name in ["fonts", "icons", "suggest"]:
        os.symlink(os.path.join(ROOT, "assets", name), os.path.join(run_dir, name))
    data = os.path.join(run_dir, "notes-data")
    os.makedirs(data)
    for i in range(1, 6):
        with open(os.path.join(data, "note-%d.md" % i), "w") as f:
            f.write("Note %d\nSome text for note number %d with a few words.\n- [ ] task a\n- [x] task b\n\n#work\n" % (i, i))
    shot = lambda name: os.path.join(run_dir, name)
    failures = []

    def check(ok, what):
        print(("  ok   " if ok else "  FAIL ") + what)
        if not ok:
            failures.append(what)

    print("Cards…")
    run(run_dir, "wait 1; shot c0.png; tap %d %d; wait 1; shot c1.png" % FIRST_CARD)
    c0, c1 = read_png(shot("c0.png")), read_png(shot("c1.png"))
    check(dark_share(c0, CARDS_LEFT) > 0.02, "the notes show as cards")
    check(dark_share(c1, CARDS_LEFT) < dark_share(c0, CARDS_LEFT) and c0 != c1, "a tap on a card opens the note")

    print("A new note, selection, copy and paste, undo and redo…")
    hold = "down %d %d; hold %d %d; up %d %d; wait 1"
    run(run_dir, "; ".join([
        "wait 1", "tap %d %d" % NEW, "wait 1", "type Smoke Vieetj", "key return", "type Buy milk and bread today",
        "wait 2", hold % (WORD * 3), "shot s1.png",
        "tap %d %d" % (WORD[0] + 50, MENU_SECOND_Y), "wait 1", "shot s2.png",
        hold % (BELOW_TEXT * 3), "shot s3.png",
        "tap 600 %d" % MENU_FIRST_Y, "wait 2", "shot s4.png",
        "tap %d %d" % UNDO, "wait 2", "shot s5.png",
        "tap %d %d" % REDO, "wait 2", "shot s6.png",
        "tap %d %d" % DONE, "wait 1", "shot s7.png",
    ]))
    s1, s2, s4, s5, s6 = (read_png(shot(n)) for n in ("s1.png", "s2.png", "s4.png", "s5.png", "s6.png"))
    check(dark_share(s1, WORD_BOX) > 0.5, "a held word is drawn black")
    check(dark_share(s1, (WORD[0] - 100, MENU_FIRST_Y - 40, WORD[0] + 300, MENU_SECOND_Y + 40)) > 0.005,
          "the selection's menu shows when the finger lifts")
    check(dark_share(s2, WORD_BOX) < 0.3, "Copy drops the selection")
    # The ink on the text's line (the cursor, 3 pixels wide, moves: a little is let pass).
    ink = lambda rows: dark_share(rows, TEXT_LINE)
    check(ink(s4) - ink(s2) > 0.01, "Paste puts the words copied in the text")
    check(abs(ink(s5) - ink(s2)) < 0.004, "Undo takes the paste back")
    check(abs(ink(s6) - ink(s4)) < 0.004, "Redo puts it again")
    saved = notes_with(run_dir, "Smoke Việt")
    check(len(saved) == 1, "Done saves the new note, typed with Telex")
    check(bool(saved) and "Buy milk and bread todaybread" in open(saved[0], encoding="utf-8").read(),
          "the note saved has the text pasted")

    print("Landscape…")
    run(run_dir, "wait 1; rotate 1; wait 1; shot l1.png; rotate 0; wait 1; shot l2.png")
    l1, l2 = read_png(shot("l1.png")), read_png(shot("l2.png"))
    check(len(l1[0]) == 1680 and dark_share(l1, THIRD_COLUMN) > 0.02, "turned to landscape, three columns of cards")
    check(len(l2[0]) == 1264 and dark_share(l2, CARDS_LEFT) > 0.02, "back in portrait, two")

    print("Trash…")
    before = len(glob.glob(os.path.join(data, "*.md")))
    run(run_dir, "; ".join(["wait 1", "tap %d %d" % FIRST_CARD, "wait 1", "tap %d %d" % TRASH, "wait 1",
                            "shot t1.png", "tap %d %d" % MOVE, "wait 1", "shot t2.png"]))
    after = len(glob.glob(os.path.join(data, "*.md")))
    trashed = glob.glob(os.path.join(data, ".trash", "*.md"))
    check(after == before - 1 and len(trashed) == 1, "a note goes to the trash after the question")

    print("Screenshots in", run_dir)
    if failures:
        print("%d check(s) failed." % len(failures))
        sys.exit(1)
    shutil.rmtree(run_dir) if os.environ.get("NOTES_SMOKE_CLEAN") else None
    print("All checks passed.")


if __name__ == "__main__":
    main()
