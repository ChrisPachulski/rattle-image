"""Writes the .rs files in the twin folders of src: the proved .rt files as plain Rust, for cargo.

It drops contracts, ghost items and Rattle's own attributes.
"""

############### Imports and constants
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCES = ["size.rt", "png/filter.rt"]
HEADER = "// Made by twin/make.py from src/{}, which is the one to edit. Nothing is proved of this copy.\n"
TOKEN = re.compile(
    r"""(?P<comment>//[^\n]*)|(?P<string>b?"(?:\\.|[^"\\])*")|(?P<char>b?'(?:\\.[^']*|[^'\\])')"""
    r"""|(?P<life>'\w+)|(?P<word>\w+)|(?P<space>\s+)|(?P<sign>.)""",
    re.S,
)
CLAUSES = {"requires", "ensures", "always", "panics_only_if"}
MARKS = re.compile(r"[ \t]*#!?\[(?:total|dialect\(\w+\)|keyed_by\(\w+\))\]\n")


############### Text
def group_end(text: str, start: int) -> int:
    """The place after the brace that closes the one at start. AnTT has quotes in names, so only braces count."""
    depth = 0
    for at in range(start, len(text)):
        depth += {"{": 1, "}": -1}.get(text[at], 0)
        if depth == 0:
            return at + 1
    raise ValueError(f"no end for the brace at {start}")


def match_end(pattern: str, text: str, at: int) -> int | None:
    found = re.compile(pattern, re.S).match(text, at)
    return found.end() if found else None


def erased_end(word: str, text: str, at: int) -> int | None:
    """Where the erased item that starts with this word at this place ends, or None if it stays."""
    if word in CLAUSES:
        brace = match_end(r"\w+\s+(?:\w+\s+)?(?=\{)", text, at)
        return None if brace is None else group_end(text, brace)
    if word == "ghost":
        brace = match_end(r"ghost\s+(?:\w+\s*[:=]\s*)?(?=\{)", text, at)
        return match_end(r"[;,]?", text, group_end(text, brace))
    if word == "impl":
        brace = match_end(r"impl(?:<[^{]*?>)?\s+Model\s+for\s+[^{]*(?=\{)", text, at)
        return None if brace is None else group_end(text, brace)
    if word == "unsafe":
        brace = match_end(r"unsafe impl<[^{]*?\sDrop for [^{]*(?=\{)", text, at)
        return None if brace is None else group_end(text, brace)
    return None


def without_proofs(text: str) -> str:
    kept, at = [], 0
    while at < len(text):
        token = TOKEN.match(text, at)
        end = erased_end(token["word"], text, at) if token["word"] else None
        kept.append("" if end else token[0])
        at = end or token.end()
    return "".join(kept)


def without_marks(text: str) -> str:
    return MARKS.sub("", text)


def without_labels(text: str) -> str:
    """The proofs name loops. No `break` or `continue` uses the names."""
    return re.sub(r"'\w+: (?=while|loop|for)", "", text)


def tidy(text: str) -> str:
    """No space that only erased text had around it."""
    no_trailing = re.sub(r"[ \t]+\n", "\n", text)
    joined = re.sub(r"\n(?:[ \t]*\n)+(?=[ \t]*[{}])", "\n", no_trailing)
    opened = re.sub(r"(?m)^((?! *//)[^\n]*\)[^\n{;]*)\n[ ]*\{$", r"\1 {", joined)
    return re.sub(r"\n{3,}", "\n\n", opened).rstrip() + "\n"


def twin(source: Path) -> str:
    plain = tidy(without_labels(without_marks(without_proofs(source.read_text()))))
    return HEADER.format(source.relative_to(ROOT / "src")) + plain


############### Files
PATHS = [ROOT / "src" / name for name in SOURCES]
FILES = {path.parent / "twin" / f"{path.stem}.rs": twin(path) for path in PATHS}

for path, text in FILES.items():
    path.parent.mkdir(exist_ok=True)
    path.write_text(text)

print(f"{len(FILES)} files, {sum(text.count(chr(10)) for text in FILES.values())} lines")
