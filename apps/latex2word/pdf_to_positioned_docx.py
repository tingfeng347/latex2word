#!/usr/bin/env python3
"""Reconstruct a PDF as a fixed-layout DOCX with visible native text.

This is a visual reconstruction mode, not the semantic LaTeX converter.
Equations use positioned glyph text (not OMML); table labels and rules remain
positioned elements (not Word tables). Unmapped glyphs and unsupported rotations
are rendered individually from their original PDF font, never as whole equations
or pages. Quarter-turn text uses native editable DrawingML textboxes.

Requires pdfplumber, pypdf, python-docx, Pillow, numpy, lxml and pdftoppm.
TeX Gyre font faces are found using --font-dir, TEX2WORD_FONT_DIR, or kpsewhich.
"""
import argparse
import datetime as dt
import json
import os
import re
import shutil
import subprocess
import unicodedata
import zipfile
import uuid
from functools import lru_cache
from pathlib import Path

import pdfplumber
from docx import Document
from docx.oxml import OxmlElement
from docx.oxml.ns import qn
from docx.shared import Pt
from pypdf import PdfReader, PdfWriter
from pypdf.generic import ContentStream, NameObject, DictionaryObject, DecodedStreamObject
from PIL import ImageFont, Image, ImageFilter
import numpy as np
from lxml import etree

from run_files import sha256, write_json

POPPLER = None
FONT_PATHS = {}
FONT_MODE = 'embedded'
NATIVE_ROTATION = True
NATIVE_MATH_TEXT = False
LAYOUT_PROFILE = 'portable'
ROTATION_CALIBRATION = {
    'portable': {'min_font_size_pt': 8.0, 'x_offset_pt': 0.0, 'y_offset_pt': 0.0},
    'wps-mac': {'min_font_size_pt': 8.0, 'x_offset_pt': -1.5, 'y_offset_pt': 1.5},
}
SYSTEM_FAMILIES = {'TeX Gyre TermesX': 'Times New Roman', 'TeX Gyre Termes Math': 'Times New Roman', 'TeX Gyre Cursor': 'Courier New', 'TeX Gyre Heros': 'Arial'}
FONT_FILES = {
    'TeX Gyre TermesX': {s: f'TeXGyreTermesX-{s}.otf' for s in ('Regular', 'Bold', 'Italic', 'BoldItalic')},
    'TeX Gyre Termes Math': {'Regular': 'texgyretermes-math.otf'},
    'TeX Gyre Cursor': {s: f'texgyrecursor-{s.lower()}.otf' for s in ('Regular', 'Bold', 'Italic', 'BoldItalic')},
    'TeX Gyre Heros': {s: f'texgyreheros-{s.lower()}.otf' for s in ('Regular', 'Bold', 'Italic', 'BoldItalic')},
}
SYSTEM_FONT_FILES = {
    'Times New Roman': {'Regular': ('Times New Roman.ttf', 'times.ttf'), 'Bold': ('Times New Roman Bold.ttf', 'timesbd.ttf'), 'Italic': ('Times New Roman Italic.ttf', 'timesi.ttf'), 'BoldItalic': ('Times New Roman Bold Italic.ttf', 'timesbi.ttf')},
    'Courier New': {'Regular': ('Courier New.ttf', 'cour.ttf'), 'Bold': ('Courier New Bold.ttf', 'courbd.ttf'), 'Italic': ('Courier New Italic.ttf', 'couri.ttf'), 'BoldItalic': ('Courier New Bold Italic.ttf', 'courbi.ttf')},
    'Arial': {'Regular': ('Arial.ttf', 'arial.ttf'), 'Bold': ('Arial Bold.ttf', 'arialbd.ttf'), 'Italic': ('Arial Italic.ttf', 'ariali.ttf'), 'BoldItalic': ('Arial Bold Italic.ttf', 'arialbi.ttf')},
}


def configure_tools(opts):
    global POPPLER, FONT_PATHS, FONT_MODE, NATIVE_ROTATION, NATIVE_MATH_TEXT, LAYOUT_PROFILE
    FONT_MODE=opts.font_mode
    NATIVE_ROTATION=opts.rotation_mode=='native'
    NATIVE_MATH_TEXT=opts.native_math_text
    LAYOUT_PROFILE=opts.layout_profile
    candidate = opts.pdftoppm or os.environ.get('TEX2WORD_PDFTOPPM') or shutil.which('pdftoppm')
    if not candidate or not Path(candidate).is_file():
        raise RuntimeError('pdftoppm not found; pass --pdftoppm or set TEX2WORD_PDFTOPPM')
    POPPLER = str(Path(candidate).resolve())
    roots = [Path(p).expanduser() for p in opts.font_dir]
    roots += [Path(p).expanduser() for p in os.environ.get('TEX2WORD_FONT_DIR', '').split(os.pathsep) if p]
    if FONT_MODE == 'system':
        roots += [Path('/System/Library/Fonts/Supplemental'), Path(os.environ.get('WINDIR', 'C:/Windows')) / 'Fonts']
    kpsewhich = shutil.which('kpsewhich')
    missing = []
    files=SYSTEM_FONT_FILES if FONT_MODE == 'system' else FONT_FILES
    for family, styles in files.items():
        for style, filenames in styles.items():
            if isinstance(filenames,str):filenames=(filenames,)
            filename=filenames[0]
            path = next((root / filename for root in roots for filename in filenames if (root / filename).is_file()), None)
            if path is None:
                path = next((found for root in roots if root.is_dir() for filename in filenames for found in sorted(root.rglob(filename))), None)
            if path is None and kpsewhich:
                result = subprocess.run([kpsewhich, filename], capture_output=True, text=True, check=False)
                found = Path(result.stdout.strip())
                if result.returncode == 0 and found.is_file():
                    path = found
            if path is None:
                missing.append(filename)
            else:
                FONT_PATHS[(family, style)] = path.resolve()
    if missing:
        raise RuntimeError('Required portable font faces not found: ' + ', '.join(missing) +
                           '. Pass --font-dir containing those files; no system font is installed by this script.')


def build_timestamp():
    epoch = int(os.environ.get('SOURCE_DATE_EPOCH', '315532800'))
    stamp = dt.datetime.fromtimestamp(epoch, dt.timezone.utc)
    if stamp.year < 1980 or stamp.year > 2107:
        raise ValueError('SOURCE_DATE_EPOCH must fall within the ZIP date range 1980–2107')
    return stamp

# Keep the PDF character code, which pdfplumber ordinarily discards. This
# allows an isolated sprite for the few original glyphs without Unicode.
import pdfminer.converter
import pdfplumber.page
_old_render_char=pdfminer.converter.PDFLayoutAnalyzer.render_char
def _render_char(self,matrix,font,fontsize,scaling,rise,cid,ncs,graphicstate):
    result=_old_render_char(self,matrix,font,fontsize,scaling,rise,cid,ncs,graphicstate)
    obj=self.cur_item._objs[-1]
    obj.codex_cid=cid;obj.codex_fontsize=fontsize;obj.codex_scaling=scaling;obj.codex_rise=rise
    return result
pdfminer.converter.PDFLayoutAnalyzer.render_char=_render_char
pdfplumber.page.ALL_ATTRS=pdfplumber.page.ALL_ATTRS|{'codex_cid','codex_fontsize','codex_scaling','codex_rise'}

def unmapped(ch):
    return '(cid:' in ch['text'] or any(unicodedata.category(c) in ('Co','Cc','Cs') for c in ch['text'])


def can_native_rotate(ch):
    a,b,c,d=ch['matrix'][:4]
    return (NATIVE_ROTATION and not unmapped(ch) and
            abs(a)<1e-6 and abs(d)<1e-6 and abs(b)>1e-6 and abs(c+b)<1e-6)


def wps_small_euler_label(ch):
    """Keep the source Latin text for small diagram labels, with measured advances.

    WPS 12.1 on macOS exports non-BMP Fraktur as invalid text. Use the
    mapped serif face only for tiny upright letters. Preserve larger Fraktur
    and unrelated math alphabets as source glyphs.
    """
    return (LAYOUT_PROFILE == 'wps-mac' and FONT_MODE == 'system'
            and ch['upright'] and re.fullmatch(r'(?:[A-Z]{6}\+)?EUFM\d+', ch['fontname'], re.I)
            and 0.5 <= ch.get('size', 0) <= 6 and re.fullmatch('[a-zA-Z]', ch['text']) is not None)


def wps_text_relation(ch):
    # At text size the two strokes stay distinct in WPS. Keep the source
    # sprite for subscripts and any other operator whose metrics are unknown.
    return (LAYOUT_PROFILE == 'wps-mac' and FONT_MODE == 'system'
            and ch['text'] in ('=', '≠') and ch.get('upright') and ch.get('size', 0) >= 9
            and 'txmia' in ch['fontname'].lower())


def fallback_reason(ch):
    if unmapped(ch):
        return 'unmapped'
    if not ch['upright'] and not can_native_rotate(ch):
        return 'rotated'
    # The source extension font encodes display-sized operators with the same
    # Tf as ordinary letters. A Unicode sum in a replacement font is smaller.
    if 'txexs' in ch['fontname'].lower():
        return 'extension_operator'
    if FONT_MODE == 'system':
        # NewTX's auxiliary math italic font also contains upright relation
        # operators. A substitute text face changes their stroke geometry
        # and can make the two strokes of a small equals sign look like one.
        if 'txmia' in ch['fontname'].lower() and any(
            unicodedata.category(c) == 'Sm' for c in ch['text']
        ):
            return None if (NATIVE_MATH_TEXT or wps_text_relation(ch)) else 'source_math_relation'
        if wps_small_euler_label(ch):
            return None
        if not NATIVE_MATH_TEXT and any(name in ch['fontname'].lower() for name in ('eufm','rsfs','msbm','cmex','ntxsups')):
            return 'special_math_font'
        for letter in ch['text']:
            name=unicodedata.name(letter, '')
            normalized=unicodedata.normalize('NFKD',letter)
            if any(ord(c)>0xFFFF for c in normalized):
                return 'non_bmp_without_system_mapping'
            if any(style in name for style in ('SCRIPT','FRAKTUR','DOUBLE-STRUCK','SANS-SERIF','MONOSPACE')):
                return 'special_math_alphabet'
    return None

def make_glyph_sprites(pdf_path,pages,out):
    out.mkdir(parents=True,exist_ok=True)
    reader=PdfReader(pdf_path);writer=PdfWriter();keys={};instances=[]
    for pi,page in enumerate(pages):
        fonts={}
        visited=set()
        def collect(resources):
            resources=resources.get_object()
            if id(resources) in visited:return
            visited.add(id(resources))
            for v in resources.get('/Font',{}).values():
                f=v.get_object();fonts[str(f.get('/BaseFont')).lstrip('/')]=f
            for v in resources.get('/XObject',{}).values():
                obj=v.get_object()
                if '/Resources' in obj:collect(obj['/Resources'])
        collect(reader.pages[pi]['/Resources'])
        for ch in page.chars:
            if not fallback_reason(ch) or ch['text'].isspace():
                continue
            key=(ch['fontname'],ch['codex_cid'],ch['codex_fontsize'],ch['codex_scaling'],ch['codex_rise'],tuple(ch['matrix'][:4]),tuple(ch['non_stroking_color']))
            if key not in keys:
                index=len(keys);fs=ch['codex_fontsize'];size=max(50,fs*6)
                sprite=writer.add_blank_page(width=size,height=size)
                font=fonts[ch['fontname']]
                sprite[NameObject('/Resources')]=DictionaryObject({NameObject('/Font'):DictionaryObject({NameObject('/F'):font.clone(writer)})})
                a,b,c,d=ch['matrix'][:4];color=ch['non_stroking_color']
                colors=(' '.join(map(str,color))+' rg') if len(color)==3 else (str(color[0])+' g')
                cid=ch['codex_cid'];encoded=cid.to_bytes(2 if font.get('/Subtype')=='/Type0' else 1,'big').hex()
                data=f'q {colors} BT /F {fs} Tf {ch["codex_scaling"]*100} Tz {ch["codex_rise"]} Ts {a} {b} {c} {d} {size/2} {size/2} Tm <{encoded}> Tj ET Q'
                stream=DecodedStreamObject();stream.set_data(data.encode('ascii'));sprite.replace_contents(stream)
                keys[key]={'index':index,'size':size}
            instances.append((pi,ch,key))
    if not keys:
        report = {'glyph_instances': 0, 'distinct_sprites': 0, 'unmapped_instances': 0, 'rotated_instances': 0, 'reason_counts': {}, 'counts': {}, 'instances': []}
        (out/'report.json').write_text(json.dumps(report, indent=2), encoding='utf-8')
        return {}, report
    with open(out/'glyphs.pdf','wb') as f:writer.write(f)
    subprocess.run([POPPLER,'-r','288','-png',str(out/'glyphs.pdf'),str(out/'sprite')],check=True,stdout=subprocess.DEVNULL)
    digits=len(str(len(keys)))
    for key,info in keys.items():
        source=out/f'sprite-{info["index"]+1:0{digits}}.png'
        im=Image.open(source).convert('RGB');mask=im.convert('L').point(lambda p:255 if p<250 else 0);bbox=mask.getbbox()
        if bbox:
            bbox=(max(0,bbox[0]-1),max(0,bbox[1]-1),min(im.width,bbox[2]+1),min(im.height,bbox[3]+1))
            crop=out/f'glyph-{info["index"]:04}.png'
            pixels=np.asarray(im.crop(bbox),dtype=float)
            color=text_color({'non_stroking_color':key[-1]})
            ink=np.array([int(color[i:i+2],16) for i in (0,2,4)],dtype=float)
            denominator=255-ink
            coverage=np.max(np.divide(255-pixels,denominator,out=np.zeros_like(pixels),where=denominator>0),axis=2)
            alpha=np.clip(np.rint(coverage*255),0,255).astype(np.uint8)
            rgba=np.empty((*alpha.shape,4),dtype=np.uint8);rgba[:,:,:3]=ink.astype(np.uint8);rgba[:,:,3]=alpha
            Image.fromarray(rgba).save(crop)
            info.update(path=crop,dx=bbox[0]/4-info['size']/2,dy=bbox[1]/4-info['size']/2,width=(bbox[2]-bbox[0])/4,height=(bbox[3]-bbox[1])/4)
    by_page={}
    for pi,ch,key in instances:
        info=keys[key]
        if 'path' not in info:continue
        by_page.setdefault(pi,[]).append((info['path'],(ch['matrix'][4]+info['dx'],pages[pi].height-ch['matrix'][5]+info['dy'],info['width'],info['height'])))
    counts={};reason_counts={}
    for pi,ch,key in instances:
        reason=fallback_reason(ch);reason_counts[reason]=reason_counts.get(reason,0)+1
        name=fallback_reason(ch)+':'+ch['fontname']+':'+repr(ch['text']);counts[name]=counts.get(name,0)+1
    report = {'glyph_instances': len(instances), 'distinct_sprites': len(keys), 'unmapped_instances': sum(unmapped(c) for _,c,_ in instances), 'rotated_instances': sum(not c['upright'] for _,c,_ in instances), 'extension_operator_instances': sum('txexs' in c['fontname'].lower() and not unmapped(c) and c['upright'] for _,c,_ in instances), 'reason_counts': reason_counts, 'counts': counts, 'instances': [{'page':pi+1,'font':ch['fontname'],'text':ch['text'],'cid':ch['codex_cid'],'reason':fallback_reason(ch),'bbox_pt':[ch['x0'],ch['top'],ch['x1'],ch['bottom']],'sprite':f'glyph-{keys[key]["index"]:04}.png'} for pi,ch,key in instances]}
    if sum(len(items) for items in by_page.values()) != len(instances):
        missing = [{'page': pi+1, 'font': ch['fontname'], 'text': ch['text'], 'cid': ch['codex_cid']} for pi,ch,key in instances if 'path' not in keys[key]]
        (out/'missing-glyphs.json').write_text(json.dumps(missing,indent=2,ensure_ascii=False),encoding='utf-8')
        raise RuntimeError(f'A fallback glyph produced no visible sprite; see {out / "missing-glyphs.json"}')
    (out/'report.json').write_text(json.dumps(report,indent=2,ensure_ascii=False), encoding='utf-8')
    return by_page,report

def embed_fonts(path):
    with zipfile.ZipFile(path) as z:parts={n:z.read(n) for n in z.namelist()}
    w='http://schemas.openxmlformats.org/wordprocessingml/2006/main';r='http://schemas.openxmlformats.org/officeDocument/2006/relationships';pr='http://schemas.openxmlformats.org/package/2006/relationships'
    ft=etree.fromstring(parts['word/fontTable.xml']);rels=etree.Element('{'+pr+'}Relationships',nsmap={None:pr})
    for child in list(ft):
        ft.remove(child)
    serif = font_name('Times-Roman')
    aliases = {'Courier': font_name('Courier'), 'Calibri': serif, 'Cambria': serif}
    # WPS scans unused styles and the font table for restricted fonts.
    for name in ('word/styles.xml', 'word/stylesWithEffects.xml'):
        if name not in parts:
            continue
        styles = etree.fromstring(parts[name])
        for fonts in styles.iter('{'+w+'}rFonts'):
            for attribute, value in list(fonts.attrib.items()):
                if value in aliases:
                    fonts.set(attribute, aliases[value])
        parts[name] = etree.tostring(styles, xml_declaration=True, encoding='UTF-8', standalone=True)
    a = 'http://schemas.openxmlformats.org/drawingml/2006/main'
    theme = etree.fromstring(parts['word/theme/theme1.xml'])
    for latin in theme.iter('{'+a+'}latin'):
        if latin.get('typeface') in aliases:
            latin.set('typeface', aliases[latin.get('typeface')])
    parts['word/theme/theme1.xml'] = etree.tostring(theme, xml_declaration=True, encoding='UTF-8', standalone=True)
    if FONT_MODE == 'system':
        for family in SYSTEM_FONT_FILES:
            font=etree.SubElement(ft,'{'+w+'}font');font.set('{'+w+'}name',family)
            etree.SubElement(font,'{'+w+'}family').set('{'+w+'}val','modern' if family=='Courier New' else 'roman' if family=='Times New Roman' else 'swiss')
    embedded = []
    for family,styles in (FONT_FILES.items() if FONT_MODE == 'embedded' else []):
        font=etree.SubElement(ft,'{'+w+'}font');font.set('{'+w+'}name',family)
        for style in styles:
            tag='embed'+style
            source=FONT_PATHS[(family, style)]
            source_hash=sha256(source)
            fontkey=uuid.uuid5(uuid.NAMESPACE_URL,f'{family}:{style}:{source_hash}');key=bytes.fromhex(fontkey.hex)[::-1]
            content=bytearray(source.read_bytes())
            for i in range(min(32,len(content))):content[i]^=key[i%16]
            filename='font-'+family.replace(' ','')+'-'+style+'.odttf';rid='rId'+str(len(rels)+1)
            parts['word/fonts/'+filename]=content
            emb=etree.SubElement(font,'{'+w+'}'+tag);emb.set('{'+r+'}id',rid);emb.set('{'+w+'}fontKey','{'+str(fontkey).upper()+'}');emb.set('{'+w+'}subsetted','0')
            etree.SubElement(rels,'{'+pr+'}Relationship',Id=rid,Type=r+'/font',Target='fonts/'+filename)
            embedded.append({'family': family, 'style': style, 'sha256': source_hash})
    parts['word/fontTable.xml']=etree.tostring(ft,xml_declaration=True,encoding='UTF-8',standalone=True)
    parts['word/_rels/fontTable.xml.rels']=etree.tostring(rels,xml_declaration=True,encoding='UTF-8',standalone=True)
    ct=etree.fromstring(parts['[Content_Types].xml']);ns='http://schemas.openxmlformats.org/package/2006/content-types'
    etree.SubElement(ct,'{'+ns+'}Default',Extension='odttf',ContentType='application/vnd.openxmlformats-officedocument.obfuscatedFont')
    parts['[Content_Types].xml']=etree.tostring(ct,xml_declaration=True,encoding='UTF-8',standalone=True)
    settings=etree.fromstring(parts['word/settings.xml'])
    if FONT_MODE == 'embedded':etree.SubElement(settings,'{'+w+'}embedTrueTypeFonts')
    m='http://schemas.openxmlformats.org/officeDocument/2006/math'
    for math_font in settings.iter('{'+m+'}mathFont'):
        math_font.set('{'+m+'}val',font_name('math'))
    parts['word/settings.xml']=etree.tostring(settings,xml_declaration=True,encoding='UTF-8',standalone=True)
    stamp=build_timestamp()
    with zipfile.ZipFile(path,'w',zipfile.ZIP_DEFLATED) as z:
        for n,b in sorted(parts.items()):
            info=zipfile.ZipInfo(n, date_time=stamp.timetuple()[:6])
            info.compress_type=zipfile.ZIP_DEFLATED
            info.create_system=3
            info.external_attr=0o100644 << 16
            z.writestr(info,b,compress_type=zipfile.ZIP_DEFLATED,compresslevel=9)
    return embedded

def strip_text(infile,outfile,n):
    writer=PdfWriter()
    reader=PdfReader(infile)
    for p in reader.pages[:n]: writer.add_page(p)
    seen=set()
    def clean(obj, page=False):
        if id(obj) in seen:return
        seen.add(id(obj))
        stream=ContentStream(obj.get_contents() if page else obj,writer)
        stream.operations=[(a,o) for a,o in stream.operations if o not in (b'Tj',b'TJ',b"'",b'"')]
        if page: obj.replace_contents(stream)
        else: obj.set_data(stream.get_data())
        for ref in obj.get('/Resources',{}).get('/XObject',{}).values():
            child=ref.get_object()
            if child.get('/Subtype')=='/Form':clean(child)
    for page in writer.pages:clean(page,True)
    with open(outfile,'wb') as f:writer.write(f)

def graphic_regions(path):
    image=Image.open(path).convert('RGB')
    grey=image.convert('L')
    mask=grey.point(lambda p:255 if p<250 else 0).filter(ImageFilter.MaxFilter(5))
    a=np.asarray(mask)>0
    parents=[];boxes=[];prior=[]
    def root(n):
        while parents[n]!=n:
            parents[n]=parents[parents[n]];n=parents[n]
        return n
    for y,row in enumerate(a):
        transitions=np.diff(np.concatenate(([False],row,[False])).astype(np.int8))
        starts=np.where(transitions==1)[0];ends=np.where(transitions==-1)[0]
        current=[]
        for x0,x1 in zip(starts,ends):
            matches=[root(v) for l,r,v in prior if l<=x1 and r>=x0]
            if matches:
                label=matches[0]
                for other in matches[1:]:
                    other=root(other);label=root(label)
                    if other!=label:
                        parents[other]=label
                        b=boxes[other];t=boxes[label]
                        boxes[label]=[min(b[0],t[0]),min(b[1],t[1]),max(b[2],t[2]),max(b[3],t[3])]
                b=boxes[root(label)]
                boxes[root(label)]=[min(int(x0),b[0]),min(y,b[1]),max(int(x1),b[2]),max(y+1,b[3])]
            else:
                label=len(parents);parents.append(label);boxes.append([int(x0),y,int(x1),y+1])
            current.append((int(x0),int(x1),label))
        prior=current
    result=[]
    for i,b in enumerate(boxes):
        if root(i)!=i:continue
        x0,y0,x1,y1=b
        if (x1-x0)*(y1-y0)<8:continue
        result.append((b,image.crop(b)))
    return result

def add_graphic(doc,path,bounds):
    x,y,w,h=bounds
    p=doc.add_paragraph()
    p._p.get_or_add_pPr().append(el('w:spacing',before=0,after=0,line=1,lineRule='exact'))
    run=p.add_run();inline=run.add_picture(str(path),width=Pt(w),height=Pt(h))._inline
    anchor=etree.Element('{http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing}anchor',nsmap=inline.nsmap)
    for k,v in {'distT':'0','distB':'0','distL':'0','distR':'0','simplePos':'0','relativeHeight':'0','behindDoc':'1','locked':'0','layoutInCell':'1','allowOverlap':'1'}.items():anchor.set(k,v)
    wp='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    etree.SubElement(anchor,'{'+wp+'}simplePos',x='0',y='0')
    for tag,val in [('positionH',x),('positionV',y)]:
        pos=etree.SubElement(anchor,'{'+wp+'}'+tag,relativeFrom='page')
        off=etree.SubElement(pos,'{'+wp+'}posOffset');off.text=str(round(val*12700))
    for child in list(inline):
        anchor.append(child)
        if child.tag=='{'+wp+'}effectExtent':etree.SubElement(anchor,'{'+wp+'}wrapNone')
    if anchor.find('{'+wp+'}wrapNone') is None:
        extent=anchor.find('{'+wp+'}extent');anchor.insert(list(anchor).index(extent)+1,etree.Element('{'+wp+'}wrapNone'))
    inline.getparent().replace(inline,anchor)

def el(name, **attrs):
    obj = OxmlElement(name)
    for key, value in attrs.items():
        obj.set(qn('w:'+key),str(value))
    return obj

def mapped_family(font):
    if any(x in font.lower() for x in ('txtt','txbtt','tcxtt','courier','mono')):
        return 'TeX Gyre Cursor'
    if any(x in font.lower() for x in ('helvetica','sans','arial','heros','sfss','cmss')):
        return 'TeX Gyre Heros'
    if any(x in font.lower() for x in ('symbol','math','cmsy','cmex','txsys','txbsys','txexs','newtxmi','newtxbmi','txmia','cmmi')):
        return 'TeX Gyre Termes Math'
    return 'TeX Gyre TermesX'


def font_name(font):
    family=mapped_family(font)
    return SYSTEM_FAMILIES[family] if FONT_MODE == 'system' else family


def native_text_style(ch):
    if wps_text_relation(ch):
        return ch['text'], False, False
    text=ch['text']
    math=mapped_family(ch['fontname'])=='TeX Gyre Termes Math'
    font=ch['fontname'].lower()
    bold=any(v in font for v in ('bold','btt','cmbx','cmssbx','sfrb')) and not math
    italic=any(v in font for v in ('italic','oblique','slant')) and not math
    if FONT_MODE == 'system' and math:
        names=' '.join(unicodedata.name(c,'') for c in text)
        bold='BOLD' in names
        italic='ITALIC' in names or any(v in font for v in ('newtxmi','newtxbmi','txmia','cmmi'))
        text=unicodedata.normalize('NFKD',text)
    return text,bold,italic


def text_color(ch):
    color=ch.get('non_stroking_color')
    if isinstance(color,(int,float)):color=(color,)
    if not isinstance(color,(tuple,list)):return '000000'
    if len(color)==1:color=(color[0],)*3
    elif len(color)==4:
        c,m,y,k=color;color=((1-c)*(1-k),(1-m)*(1-k),(1-y)*(1-k))
    if len(color)!=3:return '000000'
    return ''.join(f'{max(0,min(255,round(c*255))):02X}' for c in color)


def wps_rotated_cell(doc, page, chars, size):
    """Keep rotated labels as visible, searchable text in WPS exports."""
    first, last = chars[0], chars[-1]
    upwards = first['matrix'][1] > 0
    start_y = page.height - first['matrix'][5]
    length = abs(last['matrix'][5] - first['matrix'][5]) + last['adv'] * abs(last['matrix'][1])
    height = max(1, round((length + max(1, size * .1)) * 20))
    width = max(1, round(size * 20))
    # WPS positions the baseline 0.855 em into a bottom-to-top cell.
    left = round((first['matrix'][4] - size * (.855 if upwards else .145)) * 20)
    top = round(start_y * 20) - height if upwards else round(start_y * 20)
    table = doc.add_table(rows=1, cols=1)
    table.autofit = False
    properties = table._tbl.tblPr
    properties.insert(0, el('w:tblpPr', horzAnchor='page', vertAnchor='page',
                            tblpX=left, tblpY=top, leftFromText=0, rightFromText=0,
                            topFromText=0, bottomFromText=0))
    properties.insert(1, el('w:tblOverlap', val='overlap'))
    properties.find(qn('w:tblW')).attrib.update({qn('w:w'): str(width), qn('w:type'): 'dxa'})
    margins = el('w:tblCellMar')
    for side in ('top', 'left', 'bottom', 'right'):
        margins.append(el('w:' + side, w=0, type='dxa'))
    properties.append(margins)
    table.columns[0].width = Pt(width / 20)
    row = table.rows[0]
    row._tr.get_or_add_trPr().append(el('w:trHeight', val=height, hRule='exact'))
    cell = row.cells[0]
    cell.width = Pt(width / 20)
    cell._tc.get_or_add_tcPr().append(el('w:textDirection', val='btLr' if upwards else 'tbRl'))
    return cell.paragraphs[0]._p


def add_native_rotations(doc,page):
    """Write editable quarter-turn text in the requested renderer profile."""
    groups={}
    for ch in page.chars:
        if can_native_rotate(ch) and fallback_reason(ch) is None:
            scale=ch['matrix'][1]
            key=(ch['fontname'],round(ch['codex_fontsize']*abs(scale),3),round(ch['matrix'][4],2),text_color(ch),1 if scale>0 else -1)
            groups.setdefault(key,[]).append(ch)
    clusters=[]
    for chars in groups.values():
        direction=1 if chars[0]['matrix'][1]>0 else -1
        chars.sort(key=lambda ch:direction*ch['matrix'][5])
        cluster=[]
        for ch in chars:
            size=ch['codex_fontsize']*abs(ch['matrix'][1])
            if cluster and abs(ch['matrix'][5]-cluster[-1]['matrix'][5])>size*3:
                clusters.append(cluster);cluster=[]
            cluster.append(ch)
        if cluster:clusters.append(cluster)
    glyphs=0;calibrated_frames=0
    for chars in clusters:
        size = max(.5, round(chars[0]['codex_fontsize'] * abs(chars[0]['matrix'][1]) * 2) / 2)
        if LAYOUT_PROFILE == 'wps-mac':
            tp = wps_rotated_cell(doc, page, chars, size)
            calibrated_frames += 1
        else:
            tp = rotated_textbox(doc, chars, size)
        pp = tp.get_or_add_pPr()
        pp.append(el('w:spacing',before=0,after=0,line=max(1,round(size*20)),lineRule='exact'))
        for i,ch in enumerate(chars):
            text,bold,italic=native_text_style(ch);family=font_name(ch['fontname'])
            run=OxmlElement('w:r');tp.append(run);rp=OxmlElement('w:rPr');run.append(rp)
            rp.append(el('w:rFonts',ascii=family,hAnsi=family,eastAsia=family,cs=family,hint='default'))
            rp.append(el('w:sz',val=max(1,round(size*2))))
            rp.append(el('w:color',val=text_color(ch)))
            if bold:rp.append(el('w:b'))
            if italic:rp.append(el('w:i'))
            font=metric_font(family,bold,italic)
            normal_width=font.getlength(text)*size/1000
            source_width=ch['adv']*abs(ch['matrix'][1])
            stretch=max(1,min(600,round(source_width/normal_width*100))) if normal_width else 100
            rp.append(el('w:w',val=stretch));normal_width*=stretch/100
            advance=abs(chars[i+1]['matrix'][5]-ch['matrix'][5]) if i+1<len(chars) else source_width
            rp.append(el('w:spacing',val=round((advance-normal_width)*20/max(1,len(text)))))
            t=OxmlElement('w:t');t.set('{http://www.w3.org/XML/1998/namespace}space','preserve');t.text=text;run.append(t)
        glyphs+=len(chars)
    return len(clusters),glyphs,calibrated_frames

def rotated_textbox(doc, chars, size):
    wp='http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing'
    a='http://schemas.openxmlformats.org/drawingml/2006/main'
    wps='http://schemas.microsoft.com/office/word/2010/wordprocessingShape'
    x=min(ch['x0'] for ch in chars);y=min(ch['top'] for ch in chars)
    width=max(ch['x1'] for ch in chars)-x;height=max(ch['bottom'] for ch in chars)-y
    # Font half-point rounding and replacement-font advances can extend
    # the last glyph beyond the PDF's exact advance box. Add reading-end
    # room while keeping the first glyph's absolute anchor unchanged.
    padding=max(1.0,size*.1)
    if chars[0]['matrix'][1]>0:y-=padding
    height+=padding
    p=doc.add_paragraph();p._p.get_or_add_pPr().append(el('w:spacing',before=0,after=0,line=1,lineRule='exact'))
    drawing=OxmlElement('w:drawing');p.add_run()._r.append(drawing)
    anchor=etree.SubElement(drawing,'{'+wp+'}anchor',nsmap={'wp':wp,'a':a,'wps':wps},distT='0',distB='0',distL='0',distR='0',simplePos='0',relativeHeight='1',behindDoc='0',locked='0',layoutInCell='1',allowOverlap='1')
    etree.SubElement(anchor,'{'+wp+'}simplePos',x='0',y='0')
    for tag,value in [('positionH',x),('positionV',y)]:
        pos=etree.SubElement(anchor,'{'+wp+'}'+tag,relativeFrom='page');etree.SubElement(pos,'{'+wp+'}posOffset').text=str(round(value*12700))
    cx=str(round(width*12700));cy=str(round(height*12700))
    etree.SubElement(anchor,'{'+wp+'}extent',cx=cx,cy=cy)
    etree.SubElement(anchor,'{'+wp+'}wrapNone')
    shape_id=doc.part.next_id
    etree.SubElement(anchor,'{'+wp+'}docPr',id=str(shape_id),name=f'Native rotated text {shape_id}')
    etree.SubElement(anchor,'{'+wp+'}cNvGraphicFramePr')
    graphic=etree.SubElement(anchor,'{'+a+'}graphic')
    data=etree.SubElement(graphic,'{'+a+'}graphicData',uri=wps)
    shape=etree.SubElement(data,'{'+wps+'}wsp');etree.SubElement(shape,'{'+wps+'}cNvSpPr',txBox='1')
    sp=etree.SubElement(shape,'{'+wps+'}spPr');xf=etree.SubElement(sp,'{'+a+'}xfrm')
    etree.SubElement(xf,'{'+a+'}off',x='0',y='0');etree.SubElement(xf,'{'+a+'}ext',cx=cx,cy=cy)
    geometry=etree.SubElement(sp,'{'+a+'}prstGeom',prst='rect');etree.SubElement(geometry,'{'+a+'}avLst')
    etree.SubElement(sp,'{'+a+'}noFill');etree.SubElement(etree.SubElement(sp,'{'+a+'}ln'),'{'+a+'}noFill')
    textbox=etree.SubElement(shape,'{'+wps+'}txbx');content=OxmlElement('w:txbxContent');textbox.append(content)
    tp=OxmlElement('w:p');content.append(tp)
    body=etree.SubElement(shape,'{'+wps+'}bodyPr',vert='vert270' if chars[0]['matrix'][1]>0 else 'vert',wrap='none',lIns='0',tIns='0',rIns='0',bIns='0',anchor='t',anchorCtr='0')
    etree.SubElement(body,'{'+a+'}noAutofit')
    return tp


@lru_cache(maxsize=128)
def metric_font(font,bold,italic):
    style='Regular' if font=='TeX Gyre Termes Math' else 'BoldItalic' if bold and italic else 'Bold' if bold else 'Italic' if italic else 'Regular'
    return ImageFont.truetype(str(FONT_PATHS[(font,style)]),size=1000)

def add_line(doc, chars, page, offset):
    chars=sorted(chars,key=lambda c:c['x0'])
    fs=max(round(float(ch['size'])*2)/2 for ch in chars)
    base=page.height-chars[0]['matrix'][5]
    x=chars[0]['x0']; width=max(ch['x1'] for ch in chars)-x
    if base-fs*.90+offset<0:
        return False
    p=doc.add_paragraph()
    pp=p._p.get_or_add_pPr()
    frame_x = round(x * 20)
    pp.append(el('w:framePr',w=round(min(page.width-x,width+40)*20),h=round(fs*1.6*20),hRule='atLeast',wrap='none',hAnchor='page',vAnchor='page',x=frame_x,y=round((base-fs*.90+offset)*20)))
    pp.append(el('w:spacing',before=0,after=0,line=round(fs*1.1*20),lineRule='exact'))
    pp.append(el('w:ind',left=0,right=0,firstLine=0))
    pp.append(el('w:jc',val='left'))
    cursor = frame_x / 20
    for i,ch in enumerate(chars):
        text,bold,italic=native_text_style(ch)
        glyph_text=text
        if i+1<len(chars) and chars[i+1]['x0']-ch['x1']>float(ch['size'])*.14:
            text+=' '
        if not text or any(ord(c)<32 for c in text):
            continue
        r=p.add_run(text)
        rp=r._r.get_or_add_rPr()
        fname=font_name(ch['fontname'])
        size=round(float(ch['size'])*2)/2
        rp.append(el('w:rFonts',ascii=fname,hAnsi=fname,eastAsia=fname,cs=fname,hint='default'))
        rp.append(el('w:sz',val=round(size*2)))
        if bold: rp.append(el('w:b'))
        if italic: rp.append(el('w:i'))
        font=metric_font(fname,bold,italic)
        normalwidth=font.getlength(text)*size/1000
        if FONT_MODE == 'system' and glyph_text.strip():
            glyph_width=font.getlength(glyph_text)*size/1000
            stretch=max(1,min(600,round((ch['x1']-ch['x0'])/glyph_width*100))) if glyph_width else 100
            rp.append(el('w:w',val=stretch))
            normalwidth*=stretch/100
        # Quantize against the next absolute source position. Rounding each
        # advance independently can drift across a long line of text.
        next_x = chars[i+1]['x0'] if i+1<len(chars) else ch['x1']
        spacing = round((next_x - cursor - normalwidth) * 20 / len(text))
        rp.append(el('w:spacing',val=spacing))
        cursor += normalwidth + spacing * len(text) / 20
        rp.append(el('w:color',val=text_color(ch)))
    return True


def native_segments(page, compact=False):
    """Keep each baseline exact while avoiding excess floating paragraphs.

    Ordinary pages retain isolated math glyph frames. Dense figure galleries
    combine runs with the same half-point size on the same baseline; every
    glyph still has its own width/spacing and visible native Word text.
    """
    lines={}
    for ch in page.chars:
        if can_native_rotate(ch) and fallback_reason(ch) is None:
            continue
        lines.setdefault(round(ch['matrix'][5],1),[]).append(ch)
    segments=[]
    for baseline,chars in sorted(lines.items(),reverse=True):
        segment=[]
        for ch in sorted(chars,key=lambda ch:ch['x0']):
            if fallback_reason(ch):
                if segment:segments.append(segment)
                segment=[]
            elif compact:
                if segment and round(ch['size']*2)!=round(segment[-1]['size']*2):
                    segments.append(segment);segment=[]
                segment.append(ch)
            elif mapped_family(ch['fontname'])=='TeX Gyre Termes Math':
                if segment:segments.append(segment)
                segment=[];segments.append([ch])
            else:
                segment.append(ch)
        if segment:segments.append(segment)
    return segments

def main():
    builder_sha256=sha256(Path(__file__))
    parser=argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('pdf', type=Path, help='Source PDF; its visible layout is authoritative')
    parser.add_argument('output', type=Path, help='Output DOCX')
    parser.add_argument('--work-dir',type=Path,help='Directory for stripped graphics, glyph sprites and diagnostics')
    parser.add_argument('--report',type=Path,help='JSON report; defaults to OUTPUT.report.json')
    parser.add_argument('--pages',type=int,help='Only reconstruct the first N pages; default is every page')
    parser.add_argument('--offset',type=float,default=0,help='Optional native text vertical adjustment in points')
    parser.add_argument('--pdftoppm',help='Poppler executable; also TEX2WORD_PDFTOPPM or PATH')
    parser.add_argument('--font-dir',action='append',default=[],help='Search directory for font faces; repeatable, searched recursively')
    parser.add_argument('--font-mode',choices=('system','embedded'),default='system',help='system: BMP math with Times New Roman/Courier New/Arial for WPS; embedded: TeX Gyre OTF families')
    parser.add_argument('--rotation-mode',choices=('native','glyph'),default='native',help='Native quarter-turn DrawingML textboxes, or individual glyph sprites for all rotated text')
    parser.add_argument('--native-math-text',action='store_true',help='Keep representable math relation and combining glyphs as searchable native text')
    parser.add_argument('--layout-profile',choices=('portable','wps-mac'),default='portable',help='Renderer calibration: portable keeps source anchors; wps-mac shifts native rotated textboxes at least 8 pt by -1.5 pt horizontally and +1.5 pt vertically')
    opts=parser.parse_args()
    configure_tools(opts)
    stamp=build_timestamp().replace(tzinfo=None)
    if opts.pages is not None and opts.pages < 1:
        parser.error('--pages must be positive')
    opts.output.parent.mkdir(parents=True,exist_ok=True)
    work=opts.work_dir or opts.output.parent/(opts.output.stem+'-work')
    work.mkdir(parents=True,exist_ok=True)
    doc=Document()
    props=doc.core_properties
    props.created=stamp;props.modified=stamp;props.last_printed=stamp
    props.author='';props.last_modified_by='';props.revision=1
    props.title=opts.pdf.stem;props.subject='PDF visual reconstruction using positioned native text'
    props.comments='Equations are positioned glyph text, not OMML. Tables are positioned elements, not native tables.'
    normal=doc.styles['Normal']
    if FONT_MODE == 'system':normal.font.name='Times New Roman'
    normal.font.size=Pt(1)
    normal.paragraph_format.space_before=Pt(0)
    normal.paragraph_format.space_after=Pt(0)
    normal.paragraph_format.line_spacing=Pt(.05)
    graphic_dir=work/'graphics'
    graphic_dir.mkdir(parents=True,exist_ok=True)
    page_reports=[]
    with pdfplumber.open(opts.pdf) as pdf:
        pages=pdf.pages[:opts.pages]
        graphic_pdf=graphic_dir/'graphics.pdf'
        strip_text(opts.pdf,graphic_pdf,len(pages))
        subprocess.run([POPPLER,'-r','144','-png',str(graphic_pdf),str(graphic_dir/'page')],check=True,stdout=subprocess.DEVNULL)
        glyphs,glyph_report=make_glyph_sprites(opts.pdf,pages,work/'glyphs')
        word_count=0
        for i,page in enumerate(pages):
            page_report={'page':i+1,'width_pt':page.width,'height_pt':page.height,'source_glyphs':len(page.chars),'native_glyphs':0,'native_text_characters':0,'native_frames':0,'graphic_fragments':0,'raster_glyphs':len(glyphs.get(i,[]))}
            sec=doc.sections[0] if i==0 else doc.add_section(2)
            sec.page_width=Pt(page.width); sec.page_height=Pt(page.height)
            sec.left_margin=Pt(0); sec.right_margin=Pt(0); sec.top_margin=Pt(0); sec.bottom_margin=Pt(0)
            sec.header_distance=Pt(0); sec.footer_distance=Pt(0)
            first_paragraph=len(doc.paragraphs)
            image_path=graphic_dir/f'page-{i+1:0{len(str(len(pages)))}}.png'
            for j,(box,crop) in enumerate(graphic_regions(image_path)):
                out=graphic_dir/f'crop-{i+1:02}-{j:04}.png';crop.save(out)
                x0,y0,x1,y1=box
                add_graphic(doc,out,(x0/2,y0/2,(x1-x0)/2,(y1-y0)/2))
                page_report['graphic_fragments']+=1
            for path,bounds in glyphs.get(i,[]):add_graphic(doc,path,bounds)
            rotation_frames,rotation_glyphs,calibrated_rotation_frames=add_native_rotations(doc,page)
            word_count+=rotation_frames;page_report['native_frames']+=rotation_frames
            page_report['native_rotated_frames']=rotation_frames;page_report['native_rotated_glyphs']=rotation_glyphs
            page_report['calibrated_native_rotated_frames']=calibrated_rotation_frames
            page_report['native_rotation_instances']=[{'text':ch['text'],'font':ch['fontname'],'bbox_pt':[ch['x0'],ch['top'],ch['x1'],ch['bottom']]} for ch in page.chars if can_native_rotate(ch) and fallback_reason(ch) is None]
            page_report['native_glyphs']+=rotation_glyphs;page_report['native_text_characters']+=rotation_glyphs
            page_report['euler_serif_substitutions'] = [
                {'text': ch['text'], 'font': ch['fontname'], 'target': font_name(ch['fontname']),
                 'bbox_pt': [ch['x0'], ch['top'], ch['x1'], ch['bottom']]}
                for ch in page.chars if wps_small_euler_label(ch)
            ]
            segments=native_segments(page)
            other_objects=page_report['graphic_fragments']+page_report['raster_glyphs']+rotation_frames
            compact=len(segments)+other_objects>450
            if compact:
                compact_segments=native_segments(page,compact=True)
                if len(compact_segments)<len(segments):segments=compact_segments
            page_report['compact_native_lines']=compact
            def emit(chars):
                nonlocal word_count
                if not chars:return
                if not add_line(doc, chars, page, opts.offset):
                    raise RuntimeError(f'Native text frame outside page {i+1}: {chars[0]["text"]!r}')
                word_count+=1;page_report['native_frames']+=1
                page_report['native_glyphs']+=len(chars)
                page_report['native_text_characters']+=sum(len(ch['text']) for ch in chars)
            for segment in segments:emit(segment)
            # Section breaks need one normal paragraph, not one after every
            # frame. Hundreds of redundant frame anchors make LibreOffice
            # silently omit the final caption and page number on dense pages.
            anchor=doc.add_paragraph()
            anchor._p.get_or_add_pPr().append(el('w:spacing',before=0,after=0,line=1,lineRule='exact'))
            page_report['floating_objects']=page_report['native_frames']+page_report['graphic_fragments']+page_report['raster_glyphs']
            paragraphs=doc.paragraphs[first_paragraph:]
            page_report['body_paragraphs_added']=len(paragraphs)
            page_report['nonframe_anchor_paragraphs']=sum(p._p.find(qn('w:pPr')) is None or p._p.find(qn('w:pPr')).find(qn('w:framePr')) is None for p in paragraphs)
            page_reports.append(page_report)
        doc.save(opts.output)
        embedded=embed_fonts(opts.output)
    with zipfile.ZipFile(opts.output) as archive:
        xml=archive.read('word/document.xml')
        root=etree.fromstring(xml)
        native_text=''.join(root.itertext())
        if '(cid:' in native_text:raise RuntimeError('Unmapped CID leaked into visible DOCX text')
    font_sources=[{'family':family,'style':style,'basename':path.name,'path':str(path),'sha256':sha256(path)} for (family,style),path in sorted(FONT_PATHS.items())]
    report={'source_pdf':str(opts.pdf),'source_sha256':sha256(opts.pdf),'builder_sha256':builder_sha256,'output_docx':str(opts.output),'output_sha256':sha256(opts.output),'source_pages':len(pdf.pages),'output_sections':len(page_reports),'font_mode':FONT_MODE,'font_sources':font_sources,'native_frames':word_count,'native_text_characters':sum(p['native_text_characters'] for p in page_reports),'native_omml_equations':0,'native_word_tables':0,'embedded_fonts':embedded,'glyph_fallback':glyph_report,'pages':page_reports,'limitations':['Fixed layout: normal editing does not reflow text like a semantic document.','Equations are positioned visible native glyph text, not semantic OMML.','Tables use positioned native labels and rasterized graphic rules, not Word tables.','Unsupported/rotated/extension-operator glyphs are individual raster sprites, itemized in glyph_fallback.','Nontext PDF graphics are local raster fragments at 144 dpi; native chart structure is not retained.','Font mapping uses common Times New Roman/Courier New/Arial with source-width scaling and BMP mathematical letters; source font programs are not reconstructed exactly.' if FONT_MODE=='system' else 'Font mapping uses embedded TeX Gyre families; source font programs are not reconstructed exactly.']}
    report['layout_profile']=LAYOUT_PROFILE
    report['native_rotation_calibration']={**ROTATION_CALIBRATION[LAYOUT_PROFILE], 'applied_frames':sum(p['calibrated_native_rotated_frames'] for p in page_reports)}
    if any(p['native_rotated_frames'] for p in page_reports):
        report['limitations'].append('Quarter-turn text is native and editable in the DOCX. Target applications may rasterize textboxes in exported PDFs; native_rotation_instances records the affected source glyphs for separate export verification.')
    report_path=opts.report or opts.output.with_suffix('.report.json')
    write_json(report_path, report)
    print(json.dumps({'output':str(opts.output),'report':str(report_path),'sha256':report['output_sha256'],'pages':len(page_reports),'native_frames':word_count,'glyph_fallback_instances':glyph_report['glyph_instances']},indent=2))

if __name__=='__main__':
    main()
