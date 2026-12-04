"""Cut static Inter instances from the variable font, named as one family ("Inter").

GPUI's font-kit backend only uses a variable font's default instance, so weights need
static files. Run from the repo root (fetches fonttools into uv's cache):

    uvx --from fonttools python tools/instance_inter.py assets/fonts/InterVariable.ttf assets/fonts
"""
import sys
from pathlib import Path

from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

src, out = Path(sys.argv[1]), Path(sys.argv[2])
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold"}

for weight, style in WEIGHTS.items():
    font = TTFont(src)
    static = instantiateVariableFont(font, {"wght": weight, "opsz": 14}, inplace=False)
    name = static["name"]
    for rec_id in (16, 17, 25):  # typographic family/subfamily, variations PS prefix
        name.removeNames(nameID=rec_id)
    ps = f"Inter-{style}"
    name.setName("Inter", 1, 3, 1, 0x409)
    name.setName(style, 2, 3, 1, 0x409)
    name.setName(f"Inter {style}", 4, 3, 1, 0x409)
    name.setName(ps, 6, 3, 1, 0x409)
    name.setName(f"{ps};instanced from InterVariable 4.0", 3, 3, 1, 0x409)
    # Mac-platform duplicates, if any, follow suit.
    for rec in list(name.names):
        if rec.platformID == 1 and rec.nameID in (1, 2, 4, 6):
            name.removeNames(nameID=rec.nameID, platformID=1)
    os2 = static["OS/2"]
    os2.usWeightClass = weight
    os2.fsSelection = (os2.fsSelection & ~0b1100001) | (0b1000000 if weight == 400 else 0)
    static["head"].macStyle = 0
    dest = out / f"{ps}.ttf"
    static.save(dest)
    print(dest, dest.stat().st_size)
