"""Cut Draw's text fonts down to Latin letters and common signs, in a small form that
src/text.rs reads: outlines, widths and kerning.

The fonts are the @fontsource packages on npm (see README.md for names, versions and
licences). Needs fonttools and brotli.

usage: python mkfonts.py FOLDER      (where the .woff2 files are; writes *.lzo here)

Format, all little endian: "LZO1", u16 units per em, i16 ascent, i16 descent (negative),
u16 letters, u32 pairs. Each letter: u16 character, u16 width, u16 commands; then that
many commands: u8 what (0 move, 1 line, 2 curve with one handle, 3 with two) and its
points, i16 x and y. Each pair: u16 left, u16 right, i16 closer (negative) or wider.
"""
import glob, os, struct, sys
from fontTools.pens.basePen import BasePen
from fontTools.ttLib import TTFont

FONTS = {
    "sans": "inter-latin-400-normal", "sans-bold": "inter-latin-700-normal",
    "serif": "eb-garamond-latin-400-normal", "serif-bold": "eb-garamond-latin-700-normal",
    "mono": "jetbrains-mono-latin-400-normal", "mono-bold": "jetbrains-mono-latin-700-normal",
    "hand": "caveat-latin-400-normal", "hand-bold": "caveat-latin-700-normal",
    "poster": "bebas-neue-latin-400-normal",
}
CHARS = [*range(0x20, 0x7F), 0xA3, 0xA9, 0xAE, 0xB0, 0x2013, 0x2014, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2026, 0x20AC]


class Pen(BasePen):
    def __init__(self, glyphs):
        super().__init__(glyphs)
        self.out = []

    def add(self, what, *points):
        self.out.append(struct.pack("<B", what) + b"".join(struct.pack("<hh", round(x), round(y)) for x, y in points))

    def _moveTo(self, p):
        self.add(0, p)

    def _lineTo(self, p):
        self.add(1, p)

    def _qCurveToOne(self, a, p):
        self.add(2, a, p)

    def _curveToOne(self, a, b, p):
        self.add(3, a, b, p)


def pairs(font, names):
    """Kerning between the letters in `names` (from the GPOS table's pair lookups)."""
    found = {}
    if "GPOS" not in font:
        return found
    gpos = font["GPOS"].table
    lookups = {i for f in gpos.FeatureList.FeatureRecord if f.FeatureTag == "kern" for i in f.Feature.LookupListIndex}
    for i in sorted(lookups):
        seen = {}
        for sub in gpos.LookupList.Lookup[i].SubTable:
            sub = sub.ExtSubTable if sub.LookupType == 9 else sub
            if sub.LookupType != 2:
                continue
            for k, left in enumerate(sub.Coverage.glyphs):
                if left not in names:
                    continue
                if sub.Format == 1:
                    hits = [(r.SecondGlyph, r.Value1) for r in sub.PairSet[k].PairValueRecord]
                else:
                    row = sub.Class1Record[sub.ClassDef1.classDefs.get(left, 0)].Class2Record
                    hits = [(right, row[sub.ClassDef2.classDefs.get(right, 0)].Value1) for right in names]
                for right, v in hits:
                    # (The first subtable that knows a pair settles it.)
                    if right in names:
                        seen.setdefault((left, right), getattr(v, "XAdvance", 0) or 0)
        for pair, v in seen.items():
            found[pair] = found.get(pair, 0) + v
    return found


for name, file in FONTS.items():
    path, = glob.glob(os.path.join(sys.argv[1], "**", file + ".woff2"), recursive=True)
    font = TTFont(path)
    cmap, glyphs = font.getBestCmap(), font.getGlyphSet()
    chars = [c for c in CHARS if c in cmap]
    out = bytearray()
    for c in chars:
        pen = Pen(glyphs)
        glyphs[cmap[c]].draw(pen)
        out += struct.pack("<HHH", c, round(glyphs[cmap[c]].width), len(pen.out)) + b"".join(pen.out)
    kern = pairs(font, {cmap[c] for c in chars})
    back = {}
    for c in chars:
        back.setdefault(cmap[c], []).append(c)
    rows = sorted((a, b, v) for (l, r), v in kern.items() if v for a in back[l] for b in back[r] if a < 0x7F and b < 0x7F)
    for a, b, v in rows:
        out += struct.pack("<HHh", a, b, v)
    head = b"LZO1" + struct.pack("<HhhHI", font["head"].unitsPerEm, font["hhea"].ascent, font["hhea"].descent, len(chars), len(rows))
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), name + ".lzo"), "wb") as f:
        f.write(head + out)
    print(name, len(chars), "letters,", len(rows), "pairs,", len(head) + len(out), "bytes")
