#!/usr/bin/env python3
"""Render a one-slide cover with a cpt.design/1 brand."""

import argparse
import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unicodedata
from xml.etree import ElementTree as ET
from zipfile import ZIP_DEFLATED, ZipFile

sys.dont_write_bytecode = True
from brand import load_brand  # noqa: E402
from cpt_client import Cpt, run  # noqa: E402
from cpt_page import one_line  # noqa: E402


NS = {
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
}
REL = "http://schemas.openxmlformats.org/package/2006/relationships"
CT = "http://schemas.openxmlformats.org/package/2006/content-types"
SLIDE = "ppt/slides/slide1.xml"
SLIDE_RELS = "ppt/slides/_rels/slide1.xml.rels"
CONTENT_TYPES = "[Content_Types].xml"
SLIDE_WIDTH = 12192000
SLIDE_HEIGHT = 6858000
LEFT = 838200
TEXT_WIDTH = SLIDE_WIDTH - 2 * LEFT

for prefix, uri in NS.items():
    ET.register_namespace(prefix, uri)


def tag(name):
    prefix, local = name.split(":")
    return f"{{{NS[prefix]}}}{local}"


def add(root, element, **attrs):
    return ET.SubElement(root, tag(element), {key: str(value) for key, value in attrs.items()})


def solid(root, rgb):
    add(add(root, "a:solidFill"), "a:srgbClr", val=rgb)

def xml_bytes(root):
    if root.tag.startswith("{") and root.tag[1:].split("}", 1)[0] in (REL, CT):
        ET.register_namespace("", root.tag[1:].split("}", 1)[0])
    return ET.tostring(root, encoding="utf-8", xml_declaration=True)


def position(root, x, y, width, height):
    transform = add(root, "a:xfrm")
    add(transform, "a:off", x=x, y=y)
    add(transform, "a:ext", cx=width, cy=height)


def textbox(tree, number, name, text, y, height, size, color, font, is_title=False):
    if not text:
        return
    shape = add(tree, "p:sp")
    nv = add(shape, "p:nvSpPr")
    add(nv, "p:cNvPr", id=number, name=name)
    add(nv, "p:cNvSpPr", **({} if is_title else {"txBox": 1}))
    application = add(nv, "p:nvPr")
    if is_title:
        add(application, "p:ph", type="title")
    properties = add(shape, "p:spPr")
    position(properties, LEFT, y, TEXT_WIDTH, height)
    add(add(properties, "a:prstGeom", prst="rect"), "a:avLst")
    add(properties, "a:noFill")
    body = add(shape, "p:txBody")
    add(body, "a:bodyPr", wrap="none", lIns=0, rIns=0, tIns=0, bIns=0)
    add(body, "a:lstStyle")
    paragraph = add(body, "a:p")
    text_run = add(paragraph, "a:r")
    props = add(text_run, "a:rPr", lang="ja-JP", sz=size * 100, b=int(is_title))
    solid(props, color)
    add(props, "a:latin", typeface=font)
    add(props, "a:ea", typeface=font)
    add(text_run, "a:t").text = text


def picture(tree, logo):
    shape = add(tree, "p:pic")
    nv = add(shape, "p:nvPicPr")
    add(nv, "p:cNvPr", id=6, name="Brand logo", descr=logo.alt)
    add(add(nv, "p:cNvPicPr"), "a:picLocks", noChangeAspect=1)
    add(nv, "p:nvPr")
    fill = add(shape, "p:blipFill")
    add(fill, "a:blip").set(tag("r:embed"), "rIdBrandLogo")
    add(add(fill, "a:stretch"), "a:fillRect")
    props = add(shape, "p:spPr")
    scale = min(1150000 / logo.width, 950000 / logo.height)
    position(props, LEFT, 720000, round(logo.width * scale), round(logo.height * scale))
    add(add(props, "a:prstGeom", prst="rect"), "a:avLst")


def cover(base, brand, title, subtitle):
    color = {}
    for key, value in brand.tokens.items():
        if not key.startswith("color_"):
            continue
        rgb = value[1:].upper()
        color[key] = "".join(c * 2 for c in rgb) if len(rgb) == 3 else rgb
    heading = brand.tokens["font_heading"].split(",", 1)[0].strip(" '\"")
    body = brand.tokens["font_body"].split(",", 1)[0].strip(" '\"")
    with ZipFile(base) as source:
        presentation = ET.fromstring(source.read("ppt/presentation.xml"))
        slide_size = presentation.find(tag("p:sldSz"))
        if slide_size is None or (int(slide_size.get("cx")), int(slide_size.get("cy"))) != (SLIDE_WIDTH, SLIDE_HEIGHT):
            raise ValueError("the CPT renderer returned an unsupported cover slide size")
        if len(presentation.find(tag("p:sldIdLst"))) != 1:
            raise ValueError("the CPT renderer must return exactly one cover slide")
        slide = ET.fromstring(source.read(SLIDE))
        common = slide.find(tag("p:cSld"))
        tree = common.find(tag("p:spTree"))
        for shape in list(tree):
            if shape.tag == tag("p:sp"):
                tree.remove(shape)
        background = ET.Element(tag("p:bg"))
        bg_props = add(background, "p:bgPr")
        solid(bg_props, color["color_background"])
        add(bg_props, "a:effectLst")
        common.insert(0, background)
        textbox(tree, 2, "Cover title", title, 2470000, 1120000, 50, color["color_accent"], heading, True)
        textbox(tree, 3, "Subtitle", subtitle, 3890000, 820000, 24, color["color_text"], body)
        textbox(tree, 4, "Footer", brand.footer, 5880000, 520000, 16, color["color_muted"], body)
        rule = add(tree, "p:sp")
        nv = add(rule, "p:nvSpPr")
        add(nv, "p:cNvPr", id=5, name="Brand rule")
        add(nv, "p:cNvSpPr")
        add(nv, "p:nvPr")
        props = add(rule, "p:spPr")
        position(props, LEFT, 2030000, 1320000, 35000)
        add(add(props, "a:prstGeom", prst="rect"), "a:avLst")
        solid(props, color["color_rule"])
        parts = {SLIDE: slide}
        if brand.logo:
            picture(tree, brand.logo)
            rels = ET.fromstring(source.read(SLIDE_RELS))
            ET.SubElement(rels, f"{{{REL}}}Relationship", {
                "Id": "rIdBrandLogo", "Type": NS["r"] + "/image", "Target": "../media/brand-logo.png",
            })
            types = ET.fromstring(source.read(CONTENT_TYPES))
            if not any(row.get("Extension") == "png" for row in types):
                types.insert(0, ET.Element(f"{{{CT}}}Default", {"Extension": "png", "ContentType": "image/png"}))
            parts.update({SLIDE_RELS: rels, CONTENT_TYPES: types})
        data = io.BytesIO()
        with ZipFile(data, "w", ZIP_DEFLATED) as out:
            for name in source.namelist():
                payload = xml_bytes(parts[name]) if name in parts else source.read(name)
                out.writestr(name, payload)
            if brand.logo:
                out.writestr("ppt/media/brand-logo.png", brand.logo.data)
    return data.getvalue()


def fitted_line(value, field, limit):
    if value:
        one_line(value, field)
        if sum(2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in value) > limit:
            raise ValueError(f"{field} is too long for one line on the cover")
    return value


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cpt", type=Path, help="absolute CPT executable")
    parser.add_argument("design")
    parser.add_argument("out", type=Path)
    parser.add_argument("--assets")
    parser.add_argument("--title", default="議事録")
    parser.add_argument("--subtitle", default="")
    args = parser.parse_args(argv)
    if not args.cpt.is_absolute():
        raise ValueError("use an absolute CPT executable path")
    brand = load_brand(args.design, args.assets)
    title = fitted_line(one_line(args.title, "title"), "title", 32)
    subtitle = fitted_line(args.subtitle, "subtitle", 58)
    fitted_line(brand.footer, "footer", 90)
    with tempfile.TemporaryDirectory(prefix="cpt-cover-") as directory:
        folder = Path(directory)
        design, base = folder / "cover.json", folder / "cover.pptx"
        design.write_text(json.dumps({"schema": "cpt.document-design/1", "title": title,
                                     "sections": [{"kind": "slide", "title": title}]}), encoding="utf-8")
        answer = Cpt(str(args.cpt), cwd=folder).call(["document", "render", design, "--to", "pptx", "-o", base], "cpt.document-op/1", timeout=60)
        if not answer.held:
            raise ValueError("CPT document render did not produce a PowerPoint cover")
        data = cover(base, brand, title, subtitle)
    args.out.write_bytes(data)
    result = {"schema": "cpt.minutes-cover/1", "out": str(args.out),
              "sha256": hashlib.sha256(data).hexdigest(), "slides": 1, **brand.report()}
    print(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    run(main, sys.argv[1:])
