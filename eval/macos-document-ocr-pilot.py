"""Exercise the optional macOS Vision OCR engine through CPT on a synthetic table."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw, ImageFont


def pilot(cpt, folder):
    config = folder / "config"
    config.mkdir()
    tree = folder / "tree"
    work = tree / "review"
    work.mkdir(parents=True)
    (tree / ".cpt-root.toml").touch()
    label = work / ".label.toml"
    label.write_text('compartment = "review"\nallow = ["vision-document"]\n')

    image = Image.new("RGB", (1100, 660), "white")
    draw = ImageDraw.Draw(image)
    font = ImageFont.truetype("/System/Library/Fonts/Helvetica.ttc", 44)
    draw.text((80, 50), "Inventory Report", fill="black", font=font)
    japanese = ImageFont.truetype("/System/Library/Fonts/Hiragino Sans GB.ttc", 44)
    draw.text((80, 560), "東京の在庫表", fill="black", font=japanese)
    rows = [("Item", "Quantity", "Location"), ("Pencils", "120", "Tokyo"),
            ("Paper", "45", "Osaka"), ("Folders", "87", "Kyoto")]
    for row, fields in enumerate(rows):
        for column, value in enumerate(fields):
            x, y = 80 + column * 300, 150 + row * 100
            draw.rectangle((x, y, x + 300, y + 100), outline="black", width=3)
            draw.text((x + 20, y + 22), value, fill="black", font=font)
    image.save(work / "table.png")

    source = Path(__file__).resolve().parents[1] / "projects/documents/adapters/macos/document-ocr.swift"
    worker = folder / "vision-document"
    subprocess.run(
        ["swiftc", "-parse-as-library", "-module-cache-path", folder / "modules",
         source, "-o", worker], timeout=60, check=True,
    )
    (config / "connections.toml").write_text(f'''
[vision-document]
kind = "engine"
verb = "read"
exts = ["png"]
command = [{json.dumps(str(worker))}, "{{in}}"]
platforms = ["darwin"]
''')
    env = {key: value for key, value in os.environ.items() if not key.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(folder / "state"))
    command = [cpt, "read", "table.png", "--engine", "vision-document"]
    result = subprocess.run(command, cwd=work, env=env, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    assert "Inventory Report" in result.stdout and "東京の在庫表" in result.stdout, result.stdout
    for fields in rows:
        assert "| " + " | ".join(fields) + " |" in result.stdout, result.stdout
    label.write_text('compartment = "review"\nallow = []\n')
    refused = subprocess.run(command, cwd=work, env=env, capture_output=True, text=True, timeout=30)
    assert refused.returncode != 0 and "allow list" in refused.stderr, refused.stderr
    return {"rows": len(rows), "columns": len(rows[0]), "missing_label_allow": "refused"}


if __name__ == "__main__":
    if sys.platform != "darwin":
        sys.exit("this pilot requires macOS 26 or later")
    with tempfile.TemporaryDirectory(prefix="cpt-vision-document-") as temporary:
        print(json.dumps(pilot(Path(sys.argv[1]).resolve(), Path(temporary).resolve())))
