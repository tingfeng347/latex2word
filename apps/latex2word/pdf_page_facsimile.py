#!/usr/bin/env python3
"""Make an image-only DOCX, one lossless page raster per PDF page.

This output has no text layer, editable appendix or semantic Word objects.
Use pdf_to_positioned_docx.py for searchable text.
"""
import argparse
from io import BytesIO
import math
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from docx import Document
from docx.enum.section import WD_ORIENT, WD_SECTION
from docx.shared import Pt
from PIL import Image
from pypdf import PdfReader

from pdf_to_positioned_docx import add_graphic, build_timestamp, el
from run_files import file_info, sha256, write_json


def pack_pages(images, sizes, output):
    if not images or len(images) != len(sizes):
        raise ValueError("Each PDF page must have exactly one raster")
    doc = Document()
    stamp = build_timestamp().replace(tzinfo=None)
    props = doc.core_properties
    props.created = props.modified = props.last_printed = stamp
    props.author = props.last_modified_by = ""
    props.subject = "Page facsimile (image only)"
    style = doc.styles["Normal"]
    style.font.size = Pt(1)
    style.paragraph_format.line_spacing = Pt(0.05)
    style.paragraph_format.space_before = style.paragraph_format.space_after = Pt(0)
    doc.settings.element.append(el("w:doNotAutoCompressPictures"))
    for i, (image, (width, height)) in enumerate(zip(images, sizes, strict=True)):
        section = doc.add_section(WD_SECTION.NEW_PAGE) if i else doc.sections[0]
        section.orientation = WD_ORIENT.LANDSCAPE if width > height else WD_ORIENT.PORTRAIT
        section.page_width, section.page_height = Pt(width), Pt(height)
        section.left_margin = section.right_margin = Pt(0)
        section.top_margin = section.bottom_margin = Pt(0)
        section.header_distance = section.footer_distance = Pt(0)
        add_graphic(doc, image, (0, 0, width, height))
    package = BytesIO()
    doc.save(package)
    with ZipFile(package) as source, ZipFile(output, "w") as target:
        for name in sorted(source.namelist()):
            info = ZipInfo(name, date_time=stamp.timetuple()[:6])
            info.create_system = 3
            target.writestr(info, source.read(name), compress_type=ZIP_DEFLATED)


def build(source, output, dpi, pdftoppm):
    source, output = Path(source), Path(output)
    if output.suffix.lower() != '.docx' or output.resolve() == source.resolve():
        raise ValueError("Specify a separate .docx output")
    if not pdftoppm or not 72 <= dpi <= 600:
        raise ValueError("Requires pdftoppm and a resolution between 72 and 600 dpi")
    original = file_info(source)
    sizes = []
    with source.open('rb') as stream:
        for page in PdfReader(stream).pages:
            box = page.mediabox
            size = [float(x) * page.user_unit for x in (box.width, box.height)]
            if not all(math.isfinite(x) and 1 <= x <= 1584 for x in size):
                raise ValueError(f"Unsupported Word paper dimensions: {size}")
            sizes.append(size[::-1] if page.rotation % 180 else size)
    output.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=output.parent) as directory:
        root = Path(directory)
        subprocess.run([pdftoppm, '-r', str(dpi), '-png', str(source.resolve()), str(root / 'page')],
                       check=True, capture_output=True)
        images = sorted(root.glob('page-*.png'), key=lambda x: int(x.stem.split('-')[-1]))
        pages = []
        for number, (image, size) in enumerate(zip(images, sizes, strict=True), 1):
            with Image.open(image) as raster:
                if any(abs(px - pt * dpi / 72) > 1 for px, pt in zip(raster.size, size, strict=True)):
                    raise ValueError(f"Unexpected raster size on page {number}")
                pages.append(dict(page=number, size_pt=size, pixels=list(raster.size), png_sha256=sha256(image)))
        staged = root / 'pages.docx'
        pack_pages(images, sizes, staged)
        if original['sha256'] != sha256(source):
            raise ValueError("Source PDF changed during rendering")
        staged.replace(output)
    return dict(mode='page-facsimile', editable_text=False, searchable_text=False,
                source=original, output=file_info(output), dpi=dpi, pages=pages)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('pdf', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--dpi', type=int, default=300)
    parser.add_argument('--report', type=Path)
    parser.add_argument('--pdftoppm', default=os.environ.get('TEX2WORD_PDFTOPPM') or shutil.which('pdftoppm'))
    args = parser.parse_args()
    report = args.report or args.output.with_suffix('.report.json')
    if report.resolve() in {args.output.resolve(), args.pdf.resolve()}:
        parser.error('Report must be separate from input and output')
    result = build(args.pdf, args.output, args.dpi, args.pdftoppm)
    write_json(report, result)
    print(f"{len(result['pages'])} image-only pages, {args.dpi} dpi: {args.output}")


if __name__ == '__main__':
    main()
