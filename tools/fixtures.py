#!/usr/bin/python3
"""Deterministic local fixtures. All names, identifiers and amounts are synthetic."""
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont
import zlib, sys
root=Path('fixtures')
root.mkdir(exist_ok=True)
def stream(data, attrs=b''):
    return b'<< '+attrs+b' /Length %d >>\nstream\n'%len(data)+data+b'\nendstream'

def pdf(name,pages,extras=(),catalog=b'',info=b''):
    objs=[b'<< /Type /Catalog /Pages 2 0 R '+catalog+b' >>',
        b'<< /Type /Pages /Count %d /Kids ['%len(pages)+b' '.join(b'%d 0 R'%(4+i*2) for i in range(len(pages)))+b'] >>',
        b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>']
    for index,(attrs,body) in enumerate(pages):
        objs.extend([b'<< /Type /Page /Parent 2 0 R /Contents %d 0 R '%(5+index*2)+attrs+b' >>',stream(body)])
    data=bytearray(b'%PDF-1.7\n%\xe2\xe3\xcf\xd3\n')
    offsets=[]
    for i,obj in enumerate(objs+list(extras),1):
        offsets.append(len(data))
        data.extend(b'%d 0 obj\n'%i+obj+b'\nendobj\n')
    xref=len(data)
    data.extend(b'xref\n0 %d\n0000000000 65535 f \n'%(len(offsets)+1))
    for offset in offsets: data.extend(b'%010d 00000 n \n'%offset)
    data.extend(b'trailer\n<< /Root 1 0 R /Size %d '%(1+len(offsets))+info+b' >>\nstartxref\n%d\n%%%%EOF\n'%xref)
    (root/(name+'.pdf')).write_bytes(data)
def text(x,y,size,s):
    return f'BT /F {size} Tf {x} {y} Td ({s}) Tj ET\n'.encode('cp1252')
font=b'/Resources << /Font << /F 3 0 R >> >>'
crop=b'/MediaBox [0 0 360 216] /CropBox [18 36 306 180] /Rotate '
pdf('fixed',[(crop+b'90',b'')])
pdf('turns',[(crop+str(turn).encode()+b' /UserUnit '+str(unit).encode()+b' '+font,b'54 60 72 48 re f\n'+text(150,100,14,'ROTATED')) for unit in [1,2] for turn in range(0,360,90)])
scan=Image.new('RGB',(600,120),'white')
ImageDraw.Draw(scan).text((18,18),'ACCT  4812-7319',font=ImageFont.truetype('DejaVuSans.ttf',54),fill='black')
scan_obj=stream(zlib.compress(scan.tobytes()),b'/Type /XObject /Subtype /Image /Width 600 /Height 120 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode')
base=b'/MediaBox [0 0 432 540] '
head=b'0.06 0.23 0.25 rg\n'+text(32,484,22,'NORTH / STUDIO')+text(314,486,13,'INVOICE  042')+b'0.06 0.42 0.42 rg 32 464 368 3 re f\n0.11 0.14 0.18 rg\n'
page=head+text(32,420,10,'ACCOUNT NUMBER')+text(32,398,15,'4812-7319')+text(32,346,10,'BILL TO')+text(198,346,10,'ITEM')+text(342,346,10,'PRICE')+b'0.5 w 32 298 368 36 re S 174 298 m 174 334 l S 326 298 m 326 334 l S\n'+text(41,311,14,'María Núñez')+text(198,311,13,'Consulting')+text(341,311,13,'$82.40')+text(32,60,10,'SYNTHETIC  /  01')
pages=[(base+font,page),(base+font,head+text(32,420,10,'PAYMENT DETAILS')+text(32,398,15,'4812-7319')+text(32,60,10,'SYNTHETIC  /  02')),(base+b'/Resources << /XObject << /Scan 10 0 R >> >>',b'q 200 0 0 40 32 380 cm /Scan Do Q')]
pdf('invoice',pages,[scan_obj])
pdf('scan',[pages[2][:1]+(pages[2][1],)]*3,[scan_obj])
for n in (100,500): pdf(str(n),[(base+font,page+text(342,60,10,str(i+1))) for i in range(n)])
for i in range(1,9):
    im=Image.new('RGB',(160,90),'white')
    ImageDraw.Draw(im).rectangle((0,0,35,22),fill='red')
    ex=Image.Exif(); ex[274]=i
    im.save(root/f'orient{i}.jpg',quality=97,exif=ex)
im=Image.new('RGB',(900,1200),'#f6f1de')
draw=ImageDraw.Draw(im)
for y,label in [(120,'DELIVERY RECEIPT'),(300,'4812-7319'),(500,'María Núñez'),(700,'TOTAL   $82.40')]:
    draw.text((90,y),label,fill='#202426',font=ImageFont.truetype('DejaVuSans.ttf',56))
ex=Image.Exif();ex[274]=6
im.transpose(Image.Transpose.ROTATE_90).save(root/'phone.jpg',exif=ex,quality=95)
if '--large' in sys.argv: im.resize((4000,6000)).save(root/'24mp.jpg',quality=90)
for k,c in enumerate(['red','green']):
    im=Image.new('RGBA',(360,180),'white')
    ImageDraw.Draw(im).rectangle((20,30,169,99),fill=c)
    im.putpixel((300,110),(14,55,77,0))
    im.save(root/f'pair{k}.png')

# A valid incremental revision leaves the superseded Info object on disk.
# The bottom duplicate remains intentionally visible in the recipient raster.
raw_scan = Image.new('RGB',(420,60),'white')
ImageDraw.Draw(raw_scan).text((10,6),'TRAP_SCAN',font=ImageFont.truetype('DejaVuSans.ttf',38),fill='black')
raw_scan.save(root/'marker.png')
image_data = stream(raw_scan.tobytes(), b'/Type /XObject /Subtype /Image /Width 420 /Height 60 /ColorSpace /DeviceRGB /BitsPerComponent 8')
form_attrs = b'/Type /XObject /Subtype /Form /BBox [0 0 210 35] '+font
body = (text(26,480,18,'TRAP_VISIBLE')+b'3 Tr '+text(26,460,14,'TRAP_OCR')+b'0 Tr\n'
        +b'q 210 0 0 30 26 410 cm /Scan Do Q\n'
        +b'q 1 0 0 1 26 365 cm /Repeat Do Q q 1 0 0 1 26 320 cm /Repeat Do Q\n'
        +text(26,60,18,'TRAP_VISIBLE'))
resources=b'/Resources << /Font << /F 3 0 R >> /XObject << /Scan 6 0 R /Repeat 7 0 R >> >> '
attrs=base+resources+b'/Annots [8 0 R] /Thumb 10 0 R'
pdf('traps', [(attrs,body)], [
    image_data,stream(text(0,6,16,'TRAP_REPEAT'),form_attrs),
    b'<< /Type /Annot /Subtype /Stamp /Rect [26 260 236 295] /F 4 /AP << /N 9 0 R >> >>',
    stream(text(0,6,16,'TRAP_APPEARANCE'),form_attrs),
    stream(b'TRAP_THUMBNAIL!',b'/Type /XObject /Subtype /Image /Width 5 /Height 1 /ColorSpace /DeviceRGB /BitsPerComponent 8'),
    b'<< /Type /Filespec /F (synthetic.txt) /EF << /F 12 0 R >> >>',
    stream(b'TRAP_ATTACHMENT',b'/Type /EmbeddedFile'),
    b'<< /Title (TRAP_OLD_REVISION) >>'],
    catalog=b'/Names << /EmbeddedFiles << /Names [(synthetic.txt) 11 0 R] >> >>',info=b'/Info 13 0 R')
traps=root/'traps.pdf'
data=traps.read_bytes()
prev=int(data.split(b'startxref\n')[-1].splitlines()[0])
revision=b'13 0 obj\n<< /Title (TRAP_METADATA) >>\nendobj\n'
traps.write_bytes(data+revision+b'xref\n13 1\n%010d 00000 n \n'%len(data)
    +b'trailer\n<< /Root 1 0 R /Size 14 /Info 13 0 R /Prev %d >>\nstartxref\n%d\n%%%%EOF\n'%(prev,len(data)+len(revision)))
pdf('dynamic',[(base+font,page)],catalog=b'/OpenAction << /S /JavaScript /JS (disabled) >>')
pdf('signed',[(base+font,page)],[b'<< /Type /Sig /ByteRange [0 1 2 3] >>'])
pdf('bad-rotation',[(base+font+b' /Rotate 45',page)])
pdf('no-appearance',[(base+font+b' /Annots [6 0 R]',page)],[b'<< /Type /Annot /Subtype /Widget /Rect [40 40 140 80] >>'])
pdf('filled',[(base+font+b' /Annots [6 0 R]',page)],[
    b'<< /Type /Annot /Subtype /Widget /FT /Tx /T (field) /V (FILLED) /Rect [40 240 250 275] /AP << /N 7 0 R >> >>',
    stream(text(0,6,16,'FILLED'),form_attrs)],catalog=b'/AcroForm << /Fields [6 0 R] >>')
pdf('mixed',[(crop+b'90',b''), (base+font,page),(crop+b'180 /UserUnit 2',b'')])
from PIL import ImageCms
profile=bytearray(ImageCms.ImageCmsProfile(ImageCms.createProfile('sRGB')).tobytes())
profile[24:36]=bytes.fromhex('07e800010001000000000000')
Image.open(root/'pair0.png').save(root/'profile.png',icc_profile=bytes(profile))
Image.open(root/'pair0.png').save(root/'animated.png',save_all=True,append_images=[Image.open(root/'pair1.png')])
