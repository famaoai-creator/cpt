#!/usr/bin/env python3
"""Export a cpt.design/1 definition as a DESIGN.md reference note."""

import argparse
import hashlib
import html
import json
from pathlib import Path
import sys

sys.dont_write_bytecode = True
from brand import load_brand  # noqa: E402
from cpt_client import run  # noqa: E402


def code(text):
    return "`" + str(text).replace("`", "\\`").replace("|", "\\|").replace("\n", " ") + "`"


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("design")
    parser.add_argument("out", type=Path)
    parser.add_argument("--assets")
    args = parser.parse_args(argv)
    brand = load_brand(args.design, args.assets)
    tokens = brand.tokens
    front_matter = {
        "name": brand.name,
        "colors": {key.removeprefix("color_"): value for key, value in tokens.items() if key.startswith("color_")},
        "typography": {
            "body": {"fontFamily": tokens["font_body"], "fontSize": tokens["size_base"]},
            "heading": {"fontFamily": tokens["font_heading"]},
            "mono": {"fontFamily": tokens["font_mono"]},
        },
    }
    # JSON flow syntax is also YAML 1.2. All scalars stay explicitly quoted.
    note = [
        "---", json.dumps(front_matter, ensure_ascii=False, indent=2), "---", "",
        "# DESIGN.md", "", f"デザイン定義 {code('cpt.design/1')} / {code(brand.name)} から生成。",
        "変更するときは元の定義を更新して再生成する。", "",
        "色と書体は冒頭のデザイントークンを参照する。",
    ]
    if brand.footer:
        note.extend(["", f"フッターは {code(brand.footer)}。"])
    if brand.logo:
        note.extend(["", "## ロゴ", "", html.escape(brand.logo.alt), "",
                     f"- ファイル {code(brand.logo.path)}", f"- SHA-256 {code(brand.logo.sha256)}"])
    if brand.guidance:
        note.extend(["", "## 表現の指針", ""])
        if brand.guidance.get("tone"):
            note.append(html.escape(brand.guidance["tone"]))
        for key, title in (("principles", "守ること"), ("avoid", "避けること")):
            if brand.guidance.get(key):
                note.extend(["", f"### {title}", ""])
                note.extend(f"- {html.escape(item)}" for item in brand.guidance[key])
    if brand.examples:
        note.extend(["", "## 承認済み作例の参照", "",
                     "| 所有者 | ノート | SHA-256 |", "| --- | --- | --- |"])
        for example in brand.examples:
            note.append("| " + " | ".join(code(example[key]) for key in ("owner", "note", "sha256")) + " |")
    if brand.ignored or brand.ignored_fields:
        note.extend(["", "## 適用されなかった設定", ""])
        note.extend(f"- トークン {code(key)}" for key in brand.ignored)
        note.extend(f"- フィールド {code(key)}" for key in brand.ignored_fields)
    data = ("\n".join(note) + "\n").encode()
    args.out.write_bytes(data)
    print(json.dumps({"schema": "cpt.design-note/1", "out": str(args.out),
                      "sha256": hashlib.sha256(data).hexdigest(), **brand.report()}, ensure_ascii=False))


if __name__ == "__main__":
    run(main, sys.argv[1:])
