"""Build the Tnum test fixture: Typable Sans Regular with its digits mapped
to the tabular glyphs it already draws, renamed "Typable Sans Tnum"."""
import sys
from fontTools.ttLib import TTFont
src, out = sys.argv[1], sys.argv[2]
t = TTFont(src)
digits = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"]
for table in t["cmap"].tables:
    if not table.isUnicode():
        continue
    for i, name in enumerate(digits):
        if ord("0") + i in table.cmap:
            table.cmap[ord("0") + i] = name + ".tf"
names = t["name"]
for rec in list(names.names):
    if rec.nameID in (16, 17):
        names.removeNames(nameID=rec.nameID)
for pid, eid, lid in ((3, 1, 0x409), (1, 0, 0)):
    names.setName("Typable Sans Tnum", 1, pid, eid, lid)
    names.setName("Regular", 2, pid, eid, lid)
    names.setName("Typable Sans Tnum Regular", 4, pid, eid, lid)
    names.setName("TypableSansTnum-Regular", 6, pid, eid, lid)
    names.setName("Typable Sans Tnum Regular; test fixture built from interim 15dab21", 3, pid, eid, lid)
t.save(out)
