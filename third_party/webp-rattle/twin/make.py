"""Writes twin/src: the code of this folder's crates as one crate of plain Rust, for cargo.

It drops contracts, ghost items and Rattle's own attributes, and makes each crate a module.
"""

############### Imports and constants
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CRATES = [
    "dec_common",
    "dec_vp8",
    "dec_vp8l",
    "dec_webp",
    "demux",
    "dsp_dec",
    "dsp_lossless",
    "dsp_yuv",
    "utils_vp8",
    "utils_vp8l",
    "webp",
]
HEADER = "// Made by twin/make.py from {}, which is the one to edit. Nothing is proved of this copy.\n"
LIBRARY = """// Made by twin/make.py. Nothing is proved of this copy.
//! The code of webp-rattle without its proofs, for cargo.
#![forbid(unsafe_code)]
#![allow(dead_code, unused, clippy::all)]

"""
TOKEN = re.compile(
    r"""(?P<comment>//[^\n]*)|(?P<string>b?"(?:\\.|[^"\\])*")|(?P<char>b?'(?:\\.[^']*|[^'\\])')"""
    r"""|(?P<life>'\w+)|(?P<word>\w+)|(?P<space>\s+)|(?P<sign>.)""",
    re.S,
)
ERASED = {
    "requires": r"requires\s+(?:\w+\s+)?(?=\{)",
    "ensures": r"ensures\s+(?:\w+\s+)?(?=\{)",
    "ghost": r"ghost\s+(?:\w+\s*[:=]\s*)?(?=\{)",
    "prove": r"prove!\s*(?=\{)",
}
MARKS = re.compile(r"[ \t]*#!?\[(?:total(?:\(\w+\))?|dialect\(\w+\)|targets\([^)]*\))\]\n")


############### Text
def group_end(text: str, start: int) -> int:
    """The place after the brace that closes the one at start. AnTT has quotes in names, so only braces count."""
    depth = 0
    for at in range(start, len(text)):
        depth += {"{": 1, "}": -1}.get(text[at], 0)
        if depth == 0:
            return at + 1
    raise ValueError(f"no end for the brace at {start}")


def erased_end(word: str, text: str, at: int) -> int | None:
    """Where the erased item that starts with this word at this place ends, or None if it stays."""
    head = re.compile(ERASED[word], re.S).match(text, at) if word in ERASED else None
    if head is None:
        return None
    end = group_end(text, head.end())
    return end + 1 if word == "ghost" else end


def without_proofs(text: str) -> str:
    kept, at = [], 0
    while at < len(text):
        token = TOKEN.match(text, at)
        end = erased_end(token["word"], text, at) if token["word"] else None
        kept.append("" if end else token[0])
        at = end or token.end()
    return "".join(kept)


def as_modules(text: str, crate: str) -> str:
    """Paths into a crate become paths into its module."""
    others = "|".join(name for name in CRATES if name != crate)
    own = re.sub(r"\bcrate::", f"crate::{crate}::", text)
    return re.sub(rf"(?<![\w:])(?={others})((?:{others})::)", r"crate::\1", own)


def tidy(text: str) -> str:
    """No space that only erased text had around it."""
    no_trailing = re.sub(r"[ \t]+\n", "\n", text)
    joined = re.sub(r"\n(?:[ \t]*\n)+(?=[ \t]*[{}])", "\n", no_trailing)
    opened = re.sub(r"(?m)^((?! *//)[^\n]*\)[^\n{;]*)\n[ ]*\{$", r"\1 {", joined)
    return re.sub(r"\n{3,}", "\n\n", opened).strip() + "\n"


def twin(source: Path) -> str:
    plain = tidy(MARKS.sub("", without_proofs(source.read_text())))
    return HEADER.format(source.relative_to(ROOT)) + as_modules(plain, source.parent.parent.name)


############### Files
SOURCES = [source for crate in CRATES for source in sorted((ROOT / crate / "src").glob("*.rt"))]
MODULES = {ROOT / "twin/src" / source.parent.parent.name / f"{source.stem}.rs": twin(source) for source in SOURCES}
FILES = {path.with_stem("mod") if path.stem == "lib" else path: text for path, text in MODULES.items()} | {
    ROOT / "twin/src/lib.rs": LIBRARY + "".join(f"pub mod {crate};\n" for crate in CRATES)
}

for path, text in FILES.items():
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)

print(f"{len(FILES)} files, {sum(text.count(chr(10)) for text in FILES.values())} lines")
