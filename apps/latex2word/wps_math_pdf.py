"""Recover searchable math characters from an embedded WPS PDF font."""
from collections import Counter, defaultdict
from io import BytesIO
from pathlib import Path
import re
import tempfile

from fontTools.ttLib import TTFont
from pypdf import PdfWriter
from pypdf.generic import IndirectObject


BFCHAR = re.compile(rb"\bbeginbfchar\b(.*?)\bendbfchar\b", re.DOTALL)
MISSING = re.compile(rb"(?m)^(\s*<([0-9A-Fa-f]{4})>[^\S\r\n]+)<(?:FFFD|0000)>(?=[^\S\r\n]*\r?$)", re.IGNORECASE)


def recover_cmap(data, font_data):
    """Repair explicit missing entries with one unambiguous math code point."""
    if not any(MISSING.search(block[1]) for block in BFCHAR.finditer(data)):
        return data, 0
    codepoints = defaultdict(set)
    with TTFont(BytesIO(font_data)) as font:
        for table in font["cmap"].tables:
            if table.isUnicode():
                for codepoint, glyph in table.cmap.items():
                    codepoints[font.getGlyphID(glyph)].add(codepoint)

    count = 0

    def replace(entry):
        nonlocal count
        candidates = codepoints[int(entry[2], 16)]
        if len(candidates) != 1:
            return entry[0]
        codepoint = next(iter(candidates))
        # WPS writes placeholders for styled mathematical letters and digits.
        # Leave unencoded stretch pieces and ambiguous or unrelated glyphs alone.
        if codepoint != 0x210E and not 0x1D400 <= codepoint <= 0x1D7FF:
            return entry[0]
        count += 1
        utf16 = chr(codepoint).encode("utf-16-be").hex().upper().encode("ascii")
        return entry[1] + b"<" + utf16 + b">"

    return BFCHAR.sub(lambda block: MISSING.sub(replace, block[0]), data), count


def write_searchable_copy(source, output):
    """Append only corrected ToUnicode streams. Return the entry count."""
    writer = PdfWriter(source, incremental=True)
    font_objects = {}
    for page in writer.pages:
        resources = page.get("/Resources")
        fonts = resources.get_object().get("/Font") if resources else None
        if fonts is None:
            continue
        for ref in fonts.get_object().values():
            if isinstance(ref, IndirectObject):
                font_objects[ref] = ref.get_object()

    cmap_uses = Counter(
        font.raw_get("/ToUnicode") for font in font_objects.values()
        if "/ToUnicode" in font and isinstance(font.raw_get("/ToUnicode"), IndirectObject)
    )
    count = 0
    for font in font_objects.values():
        if font.get("/Subtype") != "/Type0" or font.get("/Encoding") != "/Identity-H":
            continue
        descendants = font.get("/DescendantFonts", [])
        if len(descendants) != 1 or "/ToUnicode" not in font:
            continue
        cmap_ref = font.raw_get("/ToUnicode")
        if not isinstance(cmap_ref, IndirectObject) or cmap_uses[cmap_ref] != 1:
            continue
        child = descendants[0].get_object()
        if child.get("/Subtype") != "/CIDFontType2" or child.get("/CIDToGIDMap") != "/Identity":
            continue
        descriptor = child["/FontDescriptor"]
        if "/FontFile2" not in descriptor:
            continue
        cmap = cmap_ref.get_object()
        if cmap.get("/Filter") not in (None, "/FlateDecode"):
            continue
        revised, recovered = recover_cmap(cmap.get_data(), descriptor["/FontFile2"].get_data())
        if recovered:
            cmap.set_data(revised)
            count += recovered

    if count:
        output = Path(output)
        with tempfile.NamedTemporaryFile(dir=output.parent) as pending:
            writer.write(pending)
            pending.flush()
            output.hardlink_to(pending.name)
    return count
