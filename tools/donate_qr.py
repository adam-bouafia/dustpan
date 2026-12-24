"""Writes assets/donate-qr.png for the PayPal donation link and checks that it decodes back to it.

Run before a release if the link changes (needs segno, zxing-cpp and pillow, in a venv):
    python tools/donate_qr.py
"""
import segno
import zxingcpp
from PIL import Image

URL = "https://paypal.me/AdamBouafia"
OUT = "assets/donate-qr.png"

segno.make(URL, error="m", micro=False).save(OUT, scale=4, border=4, dark="#14161A", light="#FFFFFF")
found = [r.text for r in zxingcpp.read_barcodes(Image.open(OUT).convert("L"))]
assert found == [URL], f"QR decodes to {found}, expected {URL}"
print(f"{OUT}: decodes to {found[0]}")
