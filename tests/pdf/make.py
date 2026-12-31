"""Makes three.pdf, locked.pdf (password "secret") and photo.pdf, which the PDF tests read.
Needs reportlab and pillow: pip install reportlab pillow; python make.py"""
import os
import tempfile

from PIL import Image
from reportlab.lib.colors import black, blue, green, red
from reportlab.lib.pdfencrypt import StandardEncryption
from reportlab.pdfgen import canvas


def make(path, lock=None):
    c = canvas.Canvas(path, pagesize=(400, 600), encrypt=lock, invariant=1)
    c.setTitle("Three pages")
    c.setAuthor("Draw's tests")
    for i, colour in enumerate([red, green, blue], 1):
        c.bookmarkPage(f"p{i}")
        c.addOutlineEntry(f"Page {i}", f"p{i}", 0)
        c.setFont("Helvetica", 24)
        c.drawString(50, 500, f"This is page {i}")
        c.setFont("Times-Roman", 12)
        c.drawString(50, 460, "The quick brown fox jumps")
        c.drawString(50, 444, "over the lazy dog.")
        c.setFillColor(colour)
        c.rect(50, 100, 300, 200, fill=1, stroke=0)
        c.setFillColor(black)
        if i == 1:
            c.linkAbsolute("go", "p3", (50, 320, 150, 340))
            c.drawString(50, 325, "To page 3")
            c.linkURL("https://example.org/", (200, 320, 300, 340))
            c.drawString(200, 325, "Out")
            c.acroForm.textfield(name="who", x=50, y=360, width=200, height=24, value="Ann")
        c.showPage()
    c.save()
    # The second page lies on its side (as many bytes as before, so every place stays right).
    parts = open(path, "rb").read().split(b"/Rotate 0 ")
    assert len(parts) == 4 and parts[2][:1] == b"/"
    open(path, "wb").write(parts[0] + b"/Rotate 0 " + parts[1] + b"/Rotate 90" + parts[2] + b"/Rotate 0 " + parts[3])


make("three.pdf")
make("locked.pdf", StandardEncryption("secret", strength=128))

# One page with a photo as a JPEG: a slope from blue to orange.
with tempfile.TemporaryDirectory() as d:
    jpg = os.path.join(d, "p.jpg")
    im = Image.new("RGB", (240, 160))
    im.putdata([(40 + y + x // 8, 70 + y // 2, 200 - y) for y in range(160) for x in range(240)])
    im.save(jpg, quality=80)
    c = canvas.Canvas("photo.pdf", pagesize=(300, 240), invariant=1)
    c.setFont("Helvetica", 16)
    c.drawString(20, 212, "A photo")
    c.drawImage(jpg, 20, 20, 260, 173)
    c.save()
