# Fonts

- Inter (400, 500, 600, 700) and Space Grotesk (700), downloaded from Google Fonts.
- `../../assets/NotoColorEmoji.ttf`: Noto Color Emoji 2.047 (Unicode 16.0), from Google's noto-emoji.
- All are licensed under the SIL Open Font License 1.1, which allows bundling them in the app.

## Why Inter and Space Grotesk are modified

Slint draws a character with the first font that has it. Inter also draws a few characters that are
emoji (❤ ♥ ☀ ⚠ ▶ ◀ ⬆ ⬜ ‼ ⁉ ↔ ↕ ↖ ↗ ↘ ↙ ↩ ↪ ⏏ Ⓜ ▪), so they came out black and white. Those 21
entries were removed from the fonts' character maps, so they fall through to the emoji font:

```python
from fontTools.ttLib import TTFont
drop = [0x203C, 0x2049, 0x2194, 0x2195, 0x2196, 0x2197, 0x2198, 0x2199, 0x21A9, 0x21AA, 0x23CF,
        0x24C2, 0x25AA, 0x25B6, 0x25C0, 0x2600, 0x2665, 0x26A0, 0x2764, 0x2B06, 0x2B1C]
font = TTFont(path)
for table in font["cmap"].tables:
    for c in drop:
        table.cmap.pop(c, None)
font.save(path)
```

Run it again after replacing a font file with a newer one.
