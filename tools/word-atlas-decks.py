#!/usr/bin/env python3
"""Flashcards decks from Word Atlas (Vietnamese edition, word-atlas-vi.json).

One deck per topic, `Word Atlas - <Topic>.tsv`, its words from A1 to C2 (new cards come
in the deck's order). The file names are ASCII: /mnt/us drops letters outside Latin-1
(`dục` is stored as `d?c`).

Front: the word and its UK pronunciation. Back: each sense in Vietnamese, the first
example (English, then Vietnamese), two collocations, the level, word family and
synonyms, then the tip. Fields are quoted the way Anki quotes them, line breaks are `\\n`.

Data: Word Atlas contributors, Vietnamese adaptation by thuongtin and contributors,
CC BY 4.0 (see the README of word-atlas-vi). Pictures and audio are not used.

    python3 -I tools/word-atlas-decks.py ~/Downloads/word-atlas-vi/word-atlas-vi.json OUT_DIR
"""
import json
import sys
from pathlib import Path

TOPICS = {
    "education": "Education", "work": "Work", "technology": "Technology", "science": "Science",
    "environment": "Environment", "health": "Health", "society": "Society",
    "government": "Government and law", "economy": "Economy", "media": "Media", "arts": "Arts",
    "travel": "Travel", "city": "City", "nature": "Nature", "daily": "Daily life",
    "emotion": "Emotions", "thinking": "Thinking", "sport": "Sport", "history": "History",
}
LEVELS = ["A1", "A2", "B1", "B2", "C1", "C2"]


def clean(text):
    text = " ".join((text or "").split())
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def field(lines):
    text = "\\n".join(clean(line) for line in lines if line and line.strip())
    return '"' + text.replace('"', '""') + '"'


def card(e):
    front = [e["w"], e.get("uk") or e.get("us") or ""]
    back = []
    for s in e.get("senses", []):
        if s.get("vi"):
            back.append(f'{s.get("pos", "")} {s["vi"]}'.strip())
    if e.get("ex"):
        back.append(e["ex"][0].get("en", ""))
        back.append("→ " + e["ex"][0].get("vi", "") if e["ex"][0].get("vi") else "")
    cols = [c.replace("｜", ": ") for c in e.get("col", [])[:2]]
    if cols:
        back.append(" · ".join(cols))
    extra = [e.get("cefr", "")] + e.get("fam", [])[:2]
    if e.get("syn"):
        extra.append("≈ " + ", ".join(e["syn"][:3]))
    back.append(" · ".join(x for x in extra if x))
    if e.get("tip"):
        back.append("Mẹo: " + e["tip"])
    return field(front) + "\t" + field(back)


def main(src, out):
    entries = json.loads(Path(src).read_text(encoding="utf-8"))
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    by_topic = {}
    for i, e in enumerate(entries):
        by_topic.setdefault(e["topic"], []).append((i, e))
    for topic, items in sorted(by_topic.items()):
        items.sort(key=lambda p: (LEVELS.index(p[1]["cefr"]) if p[1].get("cefr") in LEVELS else 9, p[0]))
        name = f"Word Atlas - {TOPICS.get(topic, topic.title())}"
        lines = [f"# {name}: {len(items)} words, A1 to C2. Word Atlas contributors, "
                 "Vietnamese by thuongtin and contributors, CC BY 4.0."]
        lines += [card(e) for _, e in items]
        (out / f"{name}.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8")
        print(f"{name}.tsv: {len(items)}")


if __name__ == "__main__":
    main(*sys.argv[1:3])
