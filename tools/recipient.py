"""External inspection of synthetic files produced by the GTK release workflow."""
from pathlib import Path
import hashlib
import re
import subprocess
from PIL import Image, ImageChops, ImageStat

def run(*args):
    return subprocess.check_output(args)

def dark(im, box):
    return sum(im.convert("L").crop(box).histogram()[:125])

src = Path("fixtures/traps.pdf")
contents = src.read_bytes()
markers = (b"TRAP_VISIBLE",b"TRAP_REPEAT",b"TRAP_OCR",b"TRAP_APPEARANCE",b"TRAP_THUMBNAIL",
           b"TRAP_ATTACHMENT",b"TRAP_METADATA",b"TRAP_OLD_REVISION")
assert all(m in contents for m in markers)
assert contents.count(b"startxref")==2 and contents.count(b"/Repeat Do")==2
assert contents.count(b"TRAP_VISIBLE")==2
assert b"TRAP_OCR" in run("pdftotext",src,"-")
assert run("pdfdetach","-save","1","-o","out/attachment-control",src)==b""
assert Path("out/attachment-control").read_bytes()==b"TRAP_ATTACHMENT"
assert Image.open("fixtures/marker.png").tobytes() in contents
run("mutool","draw","-q","-o","out/control.png",src)
control=Image.open("out/control.png")
for top,bottom in [(35,65),(100,130),(140,175),(185,220),(245,280),(450,495)]:
    assert dark(control,(20,top,250,bottom))>70,(top,bottom)
assert b"4812-7319" in Path("fixtures/invoice.pdf").read_bytes()
for name,sizes in [("invoice",[(432,540)]*3),("traps",[(432,540)]),("mixed",[(144,288),(432,540),(576,288)])]:
    path=Path(f"out/{name}.pdf")
    print(run("qpdf","--check",path).decode().strip())
    assert not run("pdftotext",path,"-").strip()
    assert b"0 embedded files" in run("pdfdetach","-list",path)
    assert len(run("pdffonts",path).splitlines())==2
    info=run("pdfinfo","-box","-f","1","-l",str(len(sizes)),path).decode()
    assert f"Pages:           {len(sizes)}" in info
    assert not re.search(r"^(Title|Creator|Author|Producer|CreationDate|ModDate|Subject|Keywords):",info,re.M)
    assert "Metadata Stream: no" in info
    assert path.read_bytes().count(b"startxref")==1
    assert all(m not in path.read_bytes() for m in markers)
    run("pdfimages","-png",path,f"out/{name}")
    assert len(list(Path("out").glob(f"{name}-???.png")))==len(sizes)
    run("mutool","draw","-q","-r","72","-o",f"out/{name}-mupdf%d.png",path)
    run("pdftocairo","-png","-r","72",path,f"out/{name}-poppler")
    if name=="invoice":
        # At 72 dpi half-point strokes straddle two pixels. Resolve the ink
        # at four samples per point, and require a continuous dark rule.
        run("mutool","draw","-q","-r","288","-o","out/rules-mupdf.png",path,"1")
        run("pdftocairo","-singlefile","-png","-r","288",path,"out/rules-poppler")
        for engine in ("mupdf","poppler"):
            rules=Image.open(f"out/rules-{engine}.png").convert("L")
            for x in [32,174,326,400]:
                assert dark(rules,(4*x-4,4*206,4*x+4,4*243))>10
                assert all(min(rules.getpixel((4*x+dx,y)) for dx in range(-3,4))<125 for y in range(4*207,4*241))
    for i,size in enumerate(sizes,1):
        a=Image.open(f"out/{name}-mupdf{i}.png").convert("RGB")
        b=Image.open(f"out/{name}-poppler-{i}.png").convert("RGB")
        assert a.size==b.size==size
        assert max(ImageStat.Stat(ImageChops.difference(a,b)).mean)<5
        for view in (a,b):
            if name=="invoice":
                if i==1:
                    assert dark(view,(38,211,165,239))>90
                    assert dark(view,(335,208,398,240))>60
                box=(34,133,102,144) if i<3 else (93,121,224,159)
                assert view.crop(box).convert("L").getextrema()[1]<10
            if name=="traps":
                assert view.crop((0,0,432,319)).getbbox() is None
                assert dark(view,(20,450,250,495))>100
            if name=="mixed" and i==1:
                assert view.crop((0,0,144,9)).convert("L").getextrema()[1]<10
    print(name,"size, orientation, landmarks, metadata and two renderers passed")
photo=Image.open("out/photo.png")
assert photo.size==(900,1200) and photo.mode=="RGB" and not photo.info
assert photo.crop((79,289,476,387)).getbbox() is None
assert dark(photo,(80,495,540,585))>500 and dark(photo,(80,700,600,795))>500
for p in Path("out").glob("*.opaca"):
    assert not p.stat().st_mode & 0o077
    for marker in (*markers,b"4812-7319","María Núñez".encode(),b"\x89PNG",b"JFIF"):
        assert marker not in p.read_bytes()
for p in Path("evidence").glob("gui-*.log"):
    assert not any(m in p.read_bytes() for m in (*markers,b"4812-7319","María Núñez".encode()))
    for name in ["invoice.pdf","photo.png"]:
        assert hashlib.sha256(Path("out",name).read_bytes()).hexdigest() in p.read_text()
print("Opaque photo, unchanged visible duplicate, project and log checks passed")
