"""Visual assertion for the two synthetic browser fixtures (requires Pillow)."""
from io import BytesIO

READY = (185, 75, 52)
TYPED = (33, 134, 90)
SECOND_TAB = (56, 94, 172)


def assert_browser_frame(png, marker):
    from PIL import Image

    with Image.open(BytesIO(png), formats=["PNG"]) as image:
        assert image.size == (1024, 768), image.size
        # Sample the interior of the solid marker, away from text and edges.
        actual = image.convert("RGB").getpixel((24, 24))
    assert actual == marker, f"wrong visible page state: expected {marker}, got {actual}"
