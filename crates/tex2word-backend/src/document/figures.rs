//! Figure ownership, TikZ output, image sizing and DrawingML.

use super::{attrs, get_ppr, run, set_align, styled_paragraph, DocumentWriter, RunStyle};
use crate::{images, raster, tikz};
use tex2word_ir::crossref::figure_bookmark;
use tex2word_ir::{pyos, pystr, Figure, Image};
use tex2word_ooxml::native_controls::{FIG_SDT_TAG, FIG_SPANNING_SDT_TAG};
use tex2word_ooxml::xml::{el, qn, sub, Element};

const PIC_URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const IMAGE_REL_TYPE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

impl DocumentWriter<'_> {
    pub(super) fn figure(&mut self, block: &Figure, body: &mut Element) {
        // a tagged block SDT so the round-trip reader recovers one Figure
        let mut sdt = el("w:sdt", &[]);
        let sdtpr = sub(&mut sdt, "w:sdtPr", &[]);
        sub(
            sdtpr,
            "w:tag",
            &[(
                "w:val",
                if block.spanning {
                    FIG_SPANNING_SDT_TAG
                } else {
                    FIG_SDT_TAG
                },
            )],
        );
        if let Some(owner) = &block.roundtrip_owner {
            sub(sdtpr, "w:alias", &[("w:val", owner)]);
        }
        let mut content = el("w:sdtContent", &[]);
        if !block.subfigures.is_empty() {
            self.subfigures(block, &mut content);
        } else if block.image.is_none() && !block.blocks.is_empty() {
            // a graphic-less figure: its body is the figure content
            if !self.code_raster(block, &mut content) {
                for inner in &block.blocks {
                    self.block(inner, &mut content, "Normal");
                }
            }
        } else if block.image.is_none() {
            // no convertible graphic: try compiling TikZ, else caption-only
            for rendered in self.render_tikz(block) {
                content.append(rendered);
            }
        } else if let Some(img) = &block.image {
            let p = self.image_paragraph(img, None);
            content.append(p);
        }
        if let Some(caption) = &block.caption {
            let bookmark = figure_bookmark(block);
            // A figure SDT identifies ownership, but does not keep its paragraphs
            // on one page. Only link graphics emitted here, never arbitrary
            // body blocks (which can contain prose or explicit page requests).
            if block.subfigures.is_empty() && (block.image.is_some() || block.blocks.is_empty()) {
                for graphic in &mut content.children {
                    keep_with_next(graphic);
                }
            }
            let mut c = self.caption(
                "Figure",
                caption,
                block.label.as_deref(),
                bookmark.as_deref(),
                block.caption_numbered,
            );
            // The caption ends the chain so following prose can reflow.
            sub(get_ppr(&mut c), "w:keepLines", &[]);
            content.append(c);
        }
        sdt.append(content);
        body.append(sdt);
    }

    /// Convert supported TikZ pictures to editable DrawingML, falling back to
    /// raster output with a reported reason when native conversion is unsafe.
    fn render_tikz(&mut self, block: &Figure) -> Vec<Element> {
        if block.source.is_empty() {
            return Vec::new();
        }
        let pictures = tikz::extract_pictures(&block.source);
        if pictures.is_empty()
            && !tikz::DRAWING_ENVS
                .iter()
                .any(|env| block.source.contains(&format!("\\begin{{{env}}}")))
        {
            return Vec::new(); // no drawing at all: the parser already reported the figure
        }
        if pictures.is_empty() {
            self.report.warn(
                "figure",
                "TikZ figure not rendered: no recognized picture could be extracted",
            );
            return Vec::new();
        }

        let mut out: Vec<Element> = Vec::new();

        // Shared saved boxes and remembered positions need one TeX drawing
        // context. Keep those intact as a single raster fallback.
        if tikz::needs_composition(&block.source) {
            self.report.warn(
                "figure",
                "native editable TikZ conversion skipped because pictures share TeX drawing state; using one composed raster fallback",
            );
            let results = tikz::render_figure(
                &block.source,
                &self.preamble,
                &self.base_dir,
                self.text_width_emu,
            );
            if let Some((data, width, height)) = results.into_iter().flatten().next() {
                out.push(self.tikz_png_paragraph(&data, width, height));
            } else if let Some((data, width, height)) = tikz::render_composed_with_verbatim_listings(
                &block.source,
                &self.preamble,
                &self.base_dir,
                self.text_width_emu,
            ) {
                self.report.warn(
                    "figure",
                    "composed TikZ figure rendered with verbatim listings after the frozen minted cache could not be used; syntax highlighting was omitted",
                );
                out.push(self.tikz_png_paragraph(&data, width, height));
            } else {
                self.report.warn(
                    "figure",
                    "TikZ figure not rendered: composed PNG fallback failed",
                );
            }
            return out;
        }

        let composite = pictures.len() > 1;
        let candidates = if composite {
            vec![(
                String::new(),
                tikz::render_native_figure(
                    &block.source,
                    &self.preamble,
                    &self.base_dir,
                    self.text_width_emu,
                ),
            )]
        } else {
            pictures
                .into_iter()
                .map(|picture| {
                    let native = tikz::render_native_picture(
                        &picture,
                        &block.source,
                        &self.preamble,
                        &self.base_dir,
                    );
                    (picture, native)
                })
                .collect()
        };
        for (picture, converted) in candidates {
            let converted = converted.and_then(|mut native| {
                let drawing_id = self
                    .drawing_counter
                    .checked_add(1)
                    .and_then(|id| u32::try_from(id).ok())
                    .ok_or_else(|| "native TikZ drawing ID space exhausted".to_string())?;
                let first_shape_id = self
                    .native_shape_counter
                    .checked_add(1)
                    .and_then(|id| u32::try_from(id).ok())
                    .ok_or_else(|| "native TikZ shape ID space exhausted".to_string())?;
                let shape_count = usize::try_from(native.set_shape_id_start(first_shape_id)?)
                    .map_err(|_| "native TikZ shape count exceeds writer limits".to_string())?;
                let next_shape_counter = self
                    .native_shape_counter
                    .checked_add(shape_count)
                    .ok_or_else(|| "native TikZ shape ID space exhausted".to_string())?;
                native.set_drawing_id(drawing_id);
                self.drawing_counter = drawing_id as usize;
                self.native_shape_counter = next_shape_counter;
                Ok(native)
            });

            match converted {
                Ok(native) => {
                    let mut paragraph = styled_paragraph("Normal");
                    set_align(&mut paragraph, "center");
                    let mut run = el("w:r", &[]);
                    run.append(native.drawing);
                    paragraph.append(run);
                    out.push(paragraph);
                }
                Err(reason) => {
                    self.report.warn(
                        "figure",
                        format!(
                            "native editable TikZ conversion failed; using PNG fallback: {reason}"
                        ),
                    );
                    let fallback = if composite {
                        tikz::render_composed_fallback(
                            &block.source,
                            &self.preamble,
                            &self.base_dir,
                            self.text_width_emu,
                        )
                    } else {
                        tikz::render_picture(
                            &picture,
                            &block.source,
                            &self.preamble,
                            &self.base_dir,
                        )
                    };
                    if let Some((data, width, height)) = fallback {
                        out.push(self.tikz_png_paragraph(&data, width, height));
                    } else {
                        let fallback_reason = if tikz::available_engines().is_empty() {
                            "no TeX engine is available"
                        } else if !raster::has_pdf_support() {
                            "Poppler pdftoppm is unavailable"
                        } else {
                            "the PNG fallback compile or rasterization failed"
                        };
                        self.report.warn(
                            "figure",
                            format!("TikZ picture not rendered: {fallback_reason}"),
                        );
                    }
                }
            }
        }
        out
    }

    fn tikz_png_paragraph(&mut self, data: &[u8], width: i64, height: i64) -> Element {
        self.report
            .info("figure", "rendered TikZ picture to a PNG fallback");
        let mut paragraph = styled_paragraph("Normal");
        set_align(&mut paragraph, "center");
        let mut run = el("w:r", &[]);
        let info = images::ImageInfo {
            fmt: "png".into(),
            width_px: width,
            height_px: height,
        };
        // Raster size at DEFAULT_DPI retains the TeX picture's physical
        // dimensions; clamp oversized images to the active text column.
        let physical = width * images::EMU_PER_INCH / i64::from(raster::DEFAULT_DPI);
        let limit = physical.min(self.text_width_emu).max(1);
        run.append(self.register_and_draw(data, &info, "tikz.png", Some(limit), None));
        paragraph.append(run);
        paragraph
    }

    fn subfigures(&mut self, block: &Figure, body: &mut Element) {
        // side by side in a borderless 1-row table; each cell holds the image
        // and its "(a)" sub-caption
        let subs = &block.subfigures;
        let ncols = subs.len().max(1);
        let col_emu = (self.text_width_emu as f64 / ncols as f64) as i64 - 90000;
        let mut tbl = el("w:tbl", &[]);
        let tpr = sub(&mut tbl, "w:tblPr", &[]);
        sub(tpr, "w:tblW", &[("w:w", "0"), ("w:type", "auto")]);
        sub(tpr, "w:jc", &[("w:val", "center")]);
        let grid = sub(&mut tbl, "w:tblGrid", &[]);
        for _ in 0..ncols {
            sub(grid, "w:gridCol", &[]);
        }
        let mut tr = el("w:tr", &[]);
        // A subfigure row is one visual float. Prevent Word from splitting the
        // row between pages while leaving the surrounding body flow normal.
        let trpr = sub(&mut tr, "w:trPr", &[]);
        sub(trpr, "w:cantSplit", &[]);
        for (idx, subfig) in subs.iter().enumerate() {
            let letter = char::from_u32('a' as u32 + idx as u32).unwrap_or('?');
            let mut tc = el("w:tc", &[]);
            let tcpr = sub(&mut tc, "w:tcPr", &[]);
            sub(tcpr, "w:tcW", &[("w:w", "0"), ("w:type", "auto")]);
            match &subfig.image {
                Some(img) => {
                    let mut p = self.image_paragraph(img, Some(col_emu));
                    keep_with_next(&mut p);
                    tc.append(p);
                }
                None => {
                    let mut ph = styled_paragraph("Normal");
                    set_align(&mut ph, "center");
                    ph.append(run("[sub-figure omitted]", &RunStyle::default().italic()));
                    tc.append(ph);
                }
            }
            let mut cap = styled_paragraph("Caption");
            cap.append(run(
                &format!("({letter}) "),
                &RunStyle::default().with_flag("bold"),
            ));
            if let Some(c) = subfig.caption.as_ref().filter(|c| !c.is_empty()) {
                self.inlines(c, &mut cap);
            }
            // The panel label is the caption for this panel, so it ends the
            // image-to-caption chain. When a group caption follows the table,
            // keep each cell's final paragraph with that caption as well.
            sub(get_ppr(&mut cap), "w:keepLines", &[]);
            if block.caption.is_some() {
                keep_with_next(&mut cap);
            }
            tc.append(cap);
            tr.append(tc);
        }
        tbl.append(tr);
        body.append(tbl);
    }

    fn image_paragraph(&mut self, image: &Image, max_width_emu: Option<i64>) -> Element {
        let mut p = styled_paragraph("Normal");
        set_align(&mut p, "center");
        match self.embed_image(image, max_width_emu) {
            None => p.append(run(
                &format!("[image: {}]", image.path),
                &RunStyle::default().italic(),
            )),
            Some(drawing) => {
                let mut r = el("w:r", &[]);
                r.append(drawing);
                p.append(r);
            }
        }
        p
    }

    pub(super) fn embed_image(
        &mut self,
        image: &Image,
        max_width_emu: Option<i64>,
    ) -> Option<Element> {
        let Some(path) = self.resolve_image_path(&image.path) else {
            self.report.warn(
                "includegraphics",
                format!("image file not found: {}", image.path),
            );
            return None;
        };
        let fmt = match path.rsplit_once('.') {
            Some((_, e)) => pystr::lower(e),
            None => String::new(),
        };
        let name = pyos::basename(&path).to_string();
        if let Some(info) = images::probe(&path).filter(|i| i.embeddable()) {
            let data = std::fs::read(&path).ok()?;
            return Some(self.register_and_draw(&data, &info, &name, max_width_emu, Some(image)));
        }
        // vector formats (PDF/EPS): rasterise to PNG when a backend is available
        if matches!(fmt.as_str(), "pdf" | "eps" | "ps") {
            if let Some((data, w, h)) = raster::rasterize(&path, &fmt, raster::DEFAULT_DPI) {
                self.report.info(
                    "includegraphics",
                    format!("rasterised {fmt} -> png: {}", image.path),
                );
                let info = images::ImageInfo {
                    fmt: "png".into(),
                    width_px: w,
                    height_px: h,
                };
                return Some(self.register_and_draw(
                    &data,
                    &info,
                    &name,
                    max_width_emu,
                    Some(image),
                ));
            }
            // name the system tool that would embed it (the Python
            // reference points at its `pdf` extra instead)
            let hint = if fmt == "pdf" && !raster::has_pdf_support() {
                "install poppler (pdftoppm) to embed PDF figures".to_string()
            } else if fmt != "pdf" && !raster::has_gs() {
                "install Ghostscript (gs) to embed EPS figures".to_string()
            } else {
                format!("{fmt} rasterisation failed")
            };
            self.report.warn(
                "includegraphics",
                format!("image not embedded ({hint}): {}", image.path),
            );
            return None;
        }
        self.report.warn(
            "includegraphics",
            format!("unsupported image format '{fmt}': {}", image.path),
        );
        None
    }

    fn resolve_image_path(&self, rel: &str) -> Option<String> {
        let mut roots = vec![self.base_dir.clone()];
        roots.extend(self.image_paths.iter().map(|path| {
            if path.starts_with('/') {
                path.clone()
            } else {
                pyos::join(&self.base_dir, &[path])
            }
        }));
        for root in roots {
            let path = if rel.starts_with('/') {
                rel.to_string()
            } else {
                pyos::join(&root, &[rel])
            };
            if pyos::isfile(&path) {
                return Some(path);
            }
            // graphicx resolves a missing extension against known formats
            let base = pyos::splitext(&path).0.to_string();
            for candidate in [&path, &base] {
                for ext in [".pdf", ".png", ".jpg", ".jpeg", ".eps", ".ps"] {
                    let c = format!("{candidate}{ext}");
                    if pyos::isfile(&c) {
                        return Some(c);
                    }
                }
            }
        }
        None
    }

    pub(super) fn embed_image_bytes(&mut self, data: &[u8], fmt: &str, name: &str) -> Element {
        let info = images::probe_bytes(data, fmt);
        self.register_and_draw(data, &info, name, None, None)
    }

    fn register_and_draw(
        &mut self,
        data: &[u8],
        info: &images::ImageInfo,
        name: &str,
        max_width_emu: Option<i64>,
        image: Option<&Image>,
    ) -> Element {
        // dedup identical image bytes -> one media part + one relationship
        let rel_id = match self.media_by_hash.get(data) {
            Some((rel_id, _)) => rel_id.clone(),
            None => {
                self.image_counter += 1;
                let n = self.image_counter;
                let ext = if info.fmt == "jpg" {
                    "jpeg"
                } else {
                    info.fmt.as_str()
                };
                let rel_id = format!("rIdImg{n}");
                self.media
                    .push((format!("word/media/image{n}.{ext}"), data.to_vec()));
                self.document_rels.push(format!(
                    "<Relationship Id=\"{rel_id}\" Type=\"{IMAGE_REL_TYPE}\" Target=\"media/image{n}.{ext}\"/>"
                ));
                self.media_by_hash
                    .insert(data.to_vec(), (rel_id.clone(), n));
                rel_id
            }
        };
        // each drawing instance needs a unique wp:docPr id
        self.drawing_counter += 1;
        let draw_id = self.drawing_counter;
        let (cx, cy) = self.image_extent(info, image, max_width_emu);
        let rot = rotation(image);
        let src_rect = src_rect(info, image);
        let alt = match image {
            Some(i) if !i.alt.is_empty() => i.alt.clone(),
            _ => name.to_string(),
        };
        drawing(&rel_id, cx, cy, draw_id, name, rot, src_rect, &alt)
    }

    /// The output page's text column (width, height) in EMU.
    pub(super) fn text_box_emu(&self, columns: i64) -> (i64, i64) {
        const EMU_PER_TWIP: i64 = 635;
        let default_sz = vec![
            ("w:w".to_string(), "12240".to_string()),
            ("w:h".to_string(), "15840".to_string()),
        ];
        let default_mar = vec![
            ("w:top".to_string(), "1440".to_string()),
            ("w:right".to_string(), "1440".to_string()),
            ("w:bottom".to_string(), "1440".to_string()),
            ("w:left".to_string(), "1440".to_string()),
        ];
        let pgsz = self.page_pgsz.clone().unwrap_or(default_sz);
        let pgmar = self.page_pgmar.clone().unwrap_or(default_mar);
        let tw = |d: &[(String, String)], key: &str| -> i64 {
            let v = d
                .iter()
                .find(|(k, _)| k == key)
                .map_or("0", |(_, v)| v.as_str());
            pystr::parse_int(v).unwrap_or(0)
        };
        let w = tw(&pgsz, "w:w") - tw(&pgmar, "w:left") - tw(&pgmar, "w:right");
        let h = tw(&pgsz, "w:h") - tw(&pgmar, "w:top") - tw(&pgmar, "w:bottom");
        let columns = columns.max(1);
        let gaps = self.column_gap_twips.saturating_mul(columns - 1);
        let width = (w.max(1440).saturating_sub(gaps) / columns).max(1);
        (width * EMU_PER_TWIP, h.max(1440) * EMU_PER_TWIP)
    }

    /// Final (cx, cy) in EMU: relative sizes against the text box,
    /// `keepaspectratio` for a width+height box, clamped to the column.
    fn image_extent(
        &self,
        info: &images::ImageInfo,
        image: Option<&Image>,
        max_width_emu: Option<i64>,
    ) -> (i64, i64) {
        let nat_cx = (info.width_px * images::EMU_PER_PX) as f64;
        let nat_cy = (info.height_px * images::EMU_PER_PX) as f64;
        let truthy = |x: Option<f64>| x.filter(|v| *v != 0.0);
        let mut w = image.and_then(|i| i.width);
        let mut h = image.and_then(|i| i.height);
        if let Some(rw) = image.and_then(|i| truthy(i.rel_width)) {
            w = Some(rw * self.text_width_emu as f64);
        }
        if let Some(rh) = image.and_then(|i| truthy(i.rel_height)) {
            h = Some(rh * self.text_height_emu as f64);
        }
        let scale = image.and_then(|i| truthy(i.scale));
        let keep = image.is_some_and(|i| i.keep_aspect);
        let (cx, cy) = match (truthy(w), truthy(h)) {
            (Some(w), Some(h)) => {
                if keep && nat_cx != 0.0 && nat_cy != 0.0 {
                    let (a, b) = (w / nat_cx, h / nat_cy);
                    let f = if b < a { b } else { a }; // fit inside the box
                    (nat_cx * f, nat_cy * f)
                } else {
                    (w, h)
                }
            }
            (Some(w), None) => (
                w,
                if nat_cx != 0.0 {
                    nat_cy * w / nat_cx
                } else {
                    nat_cy
                },
            ),
            (None, Some(h)) => (
                if nat_cy != 0.0 {
                    nat_cx * h / nat_cy
                } else {
                    nat_cx
                },
                h,
            ),
            (None, None) => match scale {
                Some(s) => (nat_cx * s, nat_cy * s),
                None => {
                    let limit = max_width_emu.unwrap_or(self.text_width_emu);
                    return images::emu_size(info, Some(limit as f64));
                }
            },
        };
        let limit = max_width_emu.unwrap_or(self.text_width_emu) as f64;
        let (mut cx, mut cy) = (cx, cy);
        if cx > limit {
            cy *= limit / cx;
            cx = limit;
        }
        (cx as i64, cy as i64)
    }
}

fn keep_with_next(paragraph: &mut Element) {
    let properties = get_ppr(paragraph);
    if properties.find(&qn("w:keepNext")).is_none() {
        let index = properties
            .children
            .iter()
            .position(|property| !property.is(&qn("w:pStyle")))
            .unwrap_or(properties.children.len());
        properties.insert(index, el("w:keepNext", &[]));
    }
}

fn rotation(image: Option<&Image>) -> Option<i64> {
    let angle = image?.angle.filter(|a| *a != 0.0)?;
    // OOXML rot is 1/60000 deg, clockwise; LaTeX angle is counter-clockwise
    Some(pystr::round_half_even((-angle).rem_euclid(360.0) * 60000.0) as i64)
}

fn src_rect(info: &images::ImageInfo, image: Option<&Image>) -> Option<Vec<(String, String)>> {
    // graphicx only crops the trimmed region when `clip` is given
    let image = image?;
    let trim = image.trim.as_ref().filter(|t| !t.is_empty())?;
    if !image.clip || trim.len() != 4 {
        return None;
    }
    let or1 = |v: i64| if v == 0 { 1.0 } else { v as f64 };
    let nat_cx = or1(info.width_px * images::EMU_PER_PX);
    let nat_cy = or1(info.height_px * images::EMU_PER_PX);
    let (left, bottom, right, top) = (trim[0], trim[1], trim[2], trim[3]); // l b r t
    let pct = |v: f64, n: f64| ((v / n * 100000.0) as i64).to_string();
    Some(vec![
        ("l".into(), pct(left, nat_cx)),
        ("t".into(), pct(top, nat_cy)),
        ("r".into(), pct(right, nat_cx)),
        ("b".into(), pct(bottom, nat_cy)),
    ])
}

#[allow(clippy::too_many_arguments)]
fn drawing(
    rel_id: &str,
    cx: i64,
    cy: i64,
    n: usize,
    name: &str,
    rot: Option<i64>,
    src_rect: Option<Vec<(String, String)>>,
    alt: &str,
) -> Element {
    let mut d = el("w:drawing", &[]);
    let inline = sub(
        &mut d,
        "wp:inline",
        &[
            ("distT", "0"),
            ("distB", "0"),
            ("distL", "0"),
            ("distR", "0"),
        ],
    );
    sub(
        inline,
        "wp:extent",
        &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
    );
    sub(
        inline,
        "wp:docPr",
        &[
            ("id", &n.to_string()),
            ("name", &format!("Picture {n}")),
            ("descr", alt),
        ],
    );
    let frame = sub(inline, "wp:cNvGraphicFramePr", &[]);
    sub(frame, "a:graphicFrameLocks", &[("noChangeAspect", "1")]);
    let graphic = sub(inline, "a:graphic", &[]);
    let gdata = sub(graphic, "a:graphicData", &[("uri", PIC_URI)]);
    let pic = sub(gdata, "pic:pic", &[]);
    {
        let nv = sub(pic, "pic:nvPicPr", &[]);
        sub(
            nv,
            "pic:cNvPr",
            &[("id", "0"), ("name", name), ("descr", alt)],
        );
        sub(nv, "pic:cNvPicPr", &[]);
    }
    {
        let blipfill = sub(pic, "pic:blipFill", &[]);
        sub(blipfill, "a:blip", &[("r:embed", rel_id)]);
        if let Some(sr) = &src_rect {
            sub(blipfill, "a:srcRect", &attrs(sr));
        }
        let stretch = sub(blipfill, "a:stretch", &[]);
        sub(stretch, "a:fillRect", &[]);
    }
    let sppr = sub(pic, "pic:spPr", &[]);
    {
        let rot_s = rot.filter(|r| *r != 0).map(|r| r.to_string());
        let xattrs: Vec<(&str, &str)> = match &rot_s {
            Some(r) => vec![("rot", r.as_str())],
            None => vec![],
        };
        let xfrm = sub(sppr, "a:xfrm", &xattrs);
        sub(xfrm, "a:off", &[("x", "0"), ("y", "0")]);
        sub(
            xfrm,
            "a:ext",
            &[("cx", &cx.to_string()), ("cy", &cy.to_string())],
        );
    }
    let geom = sub(sppr, "a:prstGeom", &[("prst", "rect")]);
    sub(geom, "a:avLst", &[]);
    d
}
