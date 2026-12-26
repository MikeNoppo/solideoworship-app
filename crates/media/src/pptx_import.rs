use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use sdw_core::theme::{FontWeight, Rgb, TextAlign};
use sdw_core::{
    BoxFormat, MediaExt, MediaFit, MediaHash, MediaKind, MediaRef, PresentationDoc,
    PresentationSlide, PresentationSource, SlideBox, SlideElement, TextFormat, TextSize,
};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

use crate::MediaError;

const OLE2_MAGIC: [u8; 4] = [0xD0, 0xCF, 0x11, 0xE0];
const DEFAULT_SLIDE_CX: f32 = 12_192_000.0; // 13.333 in (16:9) in EMU
const DEFAULT_SLIDE_CY: f32 = 6_858_000.0; // 7.5 in (16:9) in EMU
const MAX_ZIP_ENTRIES: usize = 4096;
const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ExtractedImage {
    pub sha256: MediaHash,
    pub ext: MediaExt,
    pub title: Arc<str>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct PptxImportResult {
    pub doc: PresentationDoc,
    pub images: Vec<ExtractedImage>,
}

pub fn import_pptx(path: &Path) -> Result<PptxImportResult, MediaError> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    if file.read(&mut magic)? == 4 && magic == OLE2_MAGIC {
        return Err(MediaError::UnsupportedLegacyPpt);
    }
    file.seek(SeekFrom::Start(0))?;
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Presentation");
    import_pptx_reader(title, file)
}

pub fn import_pptx_reader<R: Read + Seek>(
    title: &str,
    reader: R,
) -> Result<PptxImportResult, MediaError> {
    let mut archive = ZipArchive::new(reader).map_err(|err| {
        MediaError::InvalidPresentation(format!("Could not open PPTX zip: {err}"))
    })?;
    if archive.len() > MAX_ZIP_ENTRIES {
        return Err(MediaError::InvalidPresentation(
            "PPTX archive contains too many entries.".into(),
        ));
    }

    let mut total_bytes = 0u64;
    let pres_xml = read_zip_text(&mut archive, "ppt/presentation.xml", &mut total_bytes)?;
    let (slide_cx, slide_cy, slide_rids) = parse_presentation_xml(&pres_xml)?;
    let pres_rels = read_zip_text(
        &mut archive,
        "ppt/_rels/presentation.xml.rels",
        &mut total_bytes,
    )?;
    let pres_rel_map = parse_rels_xml(&pres_rels)?;

    let mut slides = Vec::new();
    let mut images = Vec::new();
    let mut seen_hashes = HashMap::<String, MediaRef>::new();

    for (idx, rid) in slide_rids.into_iter().enumerate() {
        let Some(target) = pres_rel_map.get(&rid) else {
            continue;
        };
        let Some(slide_path) = resolve_rel_path("ppt", target) else {
            continue;
        };
        let Ok(slide_xml) = read_zip_text(&mut archive, &slide_path, &mut total_bytes) else {
            continue;
        };

        let rels_path = slide_rels_path(&slide_path);
        let rel_map = read_zip_text(&mut archive, &rels_path, &mut total_bytes)
            .ok()
            .and_then(|xml| parse_rels_xml(&xml).ok())
            .unwrap_or_default();

        let slide_dir = slide_path
            .rsplit_once('/')
            .map(|(dir, _)| dir)
            .unwrap_or("ppt/slides");

        let slide = parse_slide_xml(
            idx + 1,
            &slide_xml,
            slide_cx,
            slide_cy,
            slide_dir,
            &rel_map,
            &mut archive,
            &mut total_bytes,
            &mut images,
            &mut seen_hashes,
        )?;
        slides.push(slide);
    }

    if slides.is_empty() {
        return Err(MediaError::InvalidPresentation(
            "PPTX archive contains no readable slides.".into(),
        ));
    }

    Ok(PptxImportResult {
        doc: PresentationDoc::new(title, PresentationSource::Pptx, slides),
        images,
    })
}

fn read_zip_text<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    total_bytes: &mut u64,
) -> Result<String, MediaError> {
    let bytes = read_zip_bytes(archive, name, total_bytes)?;
    String::from_utf8(bytes)
        .map_err(|err| MediaError::InvalidPresentation(format!("Invalid UTF-8 in {name}: {err}")))
}

fn read_zip_bytes<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    total_bytes: &mut u64,
) -> Result<Vec<u8>, MediaError> {
    let entry = archive
        .by_name(name)
        .map_err(|err| MediaError::InvalidPresentation(format!("Missing {name}: {err}")))?;
    let declared = entry.size();
    if declared > MAX_ENTRY_BYTES {
        return Err(MediaError::InvalidPresentation(format!(
            "Entry {name} exceeds size limit."
        )));
    }
    let mut limited = entry.take(MAX_ENTRY_BYTES + 1);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_ENTRY_BYTES {
        return Err(MediaError::InvalidPresentation(format!(
            "Entry {name} exceeds size limit."
        )));
    }
    *total_bytes = total_bytes.saturating_add(buf.len() as u64);
    if *total_bytes > MAX_TOTAL_BYTES {
        return Err(MediaError::InvalidPresentation(
            "PPTX archive exceeds total size limit.".into(),
        ));
    }
    Ok(buf)
}

fn resolve_rel_path(base_dir: &str, target: &str) -> Option<String> {
    if target.starts_with('/') {
        let stripped = target.trim_start_matches('/');
        if stripped.contains("..") {
            return None;
        }
        return Some(stripped.to_owned());
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|p| !p.is_empty()).collect();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            seg => parts.push(seg),
        }
    }
    Some(parts.join("/"))
}

fn slide_rels_path(slide_path: &str) -> String {
    match slide_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{slide_path}.rels"),
    }
}

fn attr_value(event: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    for attr in event.attributes().flatten() {
        if attr.key.as_ref() == name {
            return String::from_utf8(attr.value.into_owned()).ok();
        }
    }
    None
}

fn local_name(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b':') {
        Some(pos) => &name[pos + 1..],
        None => name,
    }
}

fn parse_presentation_xml(xml: &str) -> Result<(f32, f32, Vec<String>), MediaError> {
    let mut reader = Reader::from_str(xml);
    let mut cx = DEFAULT_SLIDE_CX;
    let mut cy = DEFAULT_SLIDE_CY;
    let mut rids = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match local_name(e.name().as_ref()) {
                b"sldSz" => {
                    if let Some(v) = attr_value(&e, b"cx").and_then(|s| s.parse::<f32>().ok())
                        && v > 0.0
                    {
                        cx = v;
                    }
                    if let Some(v) = attr_value(&e, b"cy").and_then(|s| s.parse::<f32>().ok())
                        && v > 0.0
                    {
                        cy = v;
                    }
                }
                b"sldId" => {
                    if let Some(rid) = attr_value(&e, b"r:id") {
                        rids.push(rid);
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(MediaError::InvalidPresentation(format!(
                    "Malformed presentation.xml: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok((cx, cy, rids))
}

fn parse_rels_xml(xml: &str) -> Result<HashMap<String, String>, MediaError> {
    let mut reader = Reader::from_str(xml);
    let mut map = HashMap::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                if local_name(e.name().as_ref()) == b"Relationship"
                    && let (Some(id), Some(target)) =
                        (attr_value(&e, b"Id"), attr_value(&e, b"Target"))
                {
                    map.insert(id, target);
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(MediaError::InvalidPresentation(format!(
                    "Malformed .rels XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(map)
}

#[allow(clippy::too_many_arguments)]
fn parse_slide_xml<R: Read + Seek>(
    slide_number: usize,
    xml: &str,
    slide_cx: f32,
    slide_cy: f32,
    slide_dir: &str,
    rel_map: &HashMap<String, String>,
    archive: &mut ZipArchive<R>,
    total_bytes: &mut u64,
    images: &mut Vec<ExtractedImage>,
    seen_hashes: &mut HashMap<String, MediaRef>,
) -> Result<PresentationSlide, MediaError> {
    let mut reader = Reader::from_str(xml);
    let mut buf = Vec::new();
    let mut elements = Vec::new();
    let mut next_id = 1u32;
    let mut bg_color: Option<Rgb> = None;

    let mut in_bg = false;
    let mut in_sp = false;
    let mut in_pic = false;
    let mut in_xfrm = false;
    let mut in_tx_body = false;
    let mut in_text_run = false;

    let mut off_x = 0.0f32;
    let mut off_y = 0.0f32;
    let mut ext_cx = 0.0f32;
    let mut ext_cy = 0.0f32;
    let mut text_buf = String::new();
    let mut para_count = 0usize;
    let mut style = TextFormat::default();
    let mut embed_rid: Option<String> = None;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"bg" => in_bg = true,
                    b"sp" => {
                        in_sp = true;
                        off_x = 0.0;
                        off_y = 0.0;
                        ext_cx = 0.0;
                        ext_cy = 0.0;
                        text_buf.clear();
                        para_count = 0;
                        style = TextFormat::default();
                    }
                    b"pic" => {
                        in_pic = true;
                        off_x = 0.0;
                        off_y = 0.0;
                        ext_cx = 0.0;
                        ext_cy = 0.0;
                        embed_rid = None;
                    }
                    b"xfrm" => in_xfrm = true,
                    b"txBody" if in_sp => in_tx_body = true,
                    b"p" if in_tx_body => {
                        if para_count > 0 {
                            text_buf.push('\n');
                        }
                        para_count += 1;
                    }
                    b"pPr" if in_tx_body => {
                        if let Some(algn) = attr_value(&e, b"algn") {
                            style.align_x = match algn.as_str() {
                                "l" => Some(TextAlign::Left),
                                "ctr" => Some(TextAlign::Center),
                                "r" => Some(TextAlign::Right),
                                _ => style.align_x,
                            };
                        }
                    }
                    b"rPr" if in_tx_body => apply_run_props(&e, &mut style),
                    b"t" if in_tx_body => in_text_run = true,
                    b"srgbClr" if in_bg && bg_color.is_none() => {
                        if let Some(hex) = attr_value(&e, b"val") {
                            bg_color = Rgb::from_hex(&hex);
                        }
                    }
                    b"srgbClr" if in_tx_body && style.color.is_none() => {
                        if let Some(hex) = attr_value(&e, b"val") {
                            style.color = Rgb::from_hex(&hex);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"off" if in_xfrm => {
                        off_x = attr_value(&e, b"x")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0);
                        off_y = attr_value(&e, b"y")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0);
                    }
                    b"ext" if in_xfrm => {
                        ext_cx = attr_value(&e, b"cx")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0);
                        ext_cy = attr_value(&e, b"cy")
                            .and_then(|s| s.parse::<f32>().ok())
                            .unwrap_or(0.0);
                    }
                    b"blip" if in_pic => {
                        embed_rid = attr_value(&e, b"r:embed");
                    }
                    b"pPr" if in_tx_body => {
                        if let Some(algn) = attr_value(&e, b"algn") {
                            style.align_x = match algn.as_str() {
                                "l" => Some(TextAlign::Left),
                                "ctr" => Some(TextAlign::Center),
                                "r" => Some(TextAlign::Right),
                                _ => style.align_x,
                            };
                        }
                    }
                    b"rPr" if in_tx_body => apply_run_props(&e, &mut style),
                    b"srgbClr" if in_bg && bg_color.is_none() => {
                        if let Some(hex) = attr_value(&e, b"val") {
                            bg_color = Rgb::from_hex(&hex);
                        }
                    }
                    b"srgbClr" if in_tx_body && style.color.is_none() => {
                        if let Some(hex) = attr_value(&e, b"val") {
                            style.color = Rgb::from_hex(&hex);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(e)) if in_text_run => {
                if let Ok(decoded) = e.decode() {
                    text_buf.push_str(&decoded);
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local_name(qname.as_ref());
                match name {
                    b"bg" => in_bg = false,
                    b"xfrm" => in_xfrm = false,
                    b"t" => in_text_run = false,
                    b"txBody" => in_tx_body = false,
                    b"sp" if in_sp => {
                        in_sp = false;
                        let trimmed = text_buf.trim();
                        if !trimmed.is_empty() {
                            let bounds = if ext_cx > 0.0 && ext_cy > 0.0 {
                                SlideBox::new(
                                    off_x / slide_cx,
                                    off_y / slide_cy,
                                    ext_cx / slide_cx,
                                    ext_cy / slide_cy,
                                )
                            } else {
                                SlideBox::new(0.08, 0.15, 0.84, 0.7)
                            };
                            elements.push(SlideElement::Text {
                                id: next_id,
                                bounds,
                                text: trimmed.into(),
                                style: style.clone(),
                                box_style: BoxFormat::default(),
                            });
                            next_id += 1;
                        }
                    }
                    b"pic" if in_pic => {
                        in_pic = false;
                        if let Some(rid) = embed_rid.take()
                            && let Some(target) = rel_map.get(&rid)
                            && let Some(img_path) = resolve_rel_path(slide_dir, target)
                            && let Some(media) =
                                extract_image(archive, &img_path, total_bytes, images, seen_hashes)
                        {
                            let bounds = if ext_cx > 0.0 && ext_cy > 0.0 {
                                SlideBox::new(
                                    off_x / slide_cx,
                                    off_y / slide_cy,
                                    ext_cx / slide_cx,
                                    ext_cy / slide_cy,
                                )
                            } else {
                                SlideBox::new(0.0, 0.0, 1.0, 1.0)
                            };
                            elements.push(SlideElement::Image {
                                id: next_id,
                                bounds,
                                media,
                                fit: MediaFit::Contain,
                                opacity: 1.0,
                            });
                            next_id += 1;
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(err) => {
                return Err(MediaError::InvalidPresentation(format!(
                    "Malformed slide {slide_number} XML: {err}"
                )));
            }
            _ => {}
        }
        buf.clear();
    }

    Ok(PresentationSlide {
        label: Some(format!("Slide {slide_number}").into_boxed_str()),
        background: None,
        background_color: bg_color,
        elements,
        full_media: None,
    })
}

fn apply_run_props(e: &BytesStart<'_>, style: &mut TextFormat) {
    if style.font_weight.is_none() && attr_value(e, b"b").is_some_and(|v| v == "1" || v == "true") {
        style.font_weight = Some(FontWeight::Bold);
    }
    if !style.italic && attr_value(e, b"i").is_some_and(|v| v == "1" || v == "true") {
        style.italic = true;
    }
    if style.font_size.is_none()
        && let Some(sz) = attr_value(e, b"sz").and_then(|s| s.parse::<f32>().ok())
        && sz > 0.0
    {
        // OOXML stores font size in hundredths of a point; scale roughly onto 1080p canvas.
        let px = (sz / 100.0) * 2.0;
        style.font_size = Some(TextSize::Fixed(px));
    }
}

fn extract_image<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    img_path: &str,
    total_bytes: &mut u64,
    images: &mut Vec<ExtractedImage>,
    seen_hashes: &mut HashMap<String, MediaRef>,
) -> Option<MediaRef> {
    let ext_str = img_path.rsplit_once('.')?.1.to_ascii_lowercase();
    if !matches!(ext_str.as_str(), "png" | "jpg" | "jpeg" | "webp") {
        return None;
    }
    let ext = MediaExt::parse(&ext_str)?;
    let bytes = read_zip_bytes(archive, img_path, total_bytes).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();

    if let Some(existing) = seen_hashes.get(&digest) {
        return Some(existing.clone());
    }

    let sha256 = MediaHash::parse(&digest)?;
    let stem = img_path
        .rsplit_once('/')
        .map(|(_, file)| file)
        .unwrap_or(img_path);
    let title: Arc<str> = Arc::from(stem);
    let dims = image::load_from_memory(&bytes)
        .ok()
        .map(|img| (img.width(), img.height()));

    let media = MediaRef {
        sha256: sha256.clone(),
        ext: ext.clone(),
        title: Arc::clone(&title),
        kind: MediaKind::Image,
        width: dims.map(|(w, _)| w),
        height: dims.map(|(_, h)| h),
        duration_ms: None,
    };

    seen_hashes.insert(digest, media.clone());
    images.push(ExtractedImage {
        sha256,
        ext,
        title,
        width: dims.map(|(w, _)| w),
        height: dims.map(|(_, h)| h),
        bytes,
    });
    Some(media)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn build_minimal_pptx() -> Vec<u8> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut cursor);
            let opts = SimpleFileOptions::default();

            zip.start_file("ppt/presentation.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
                xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:sldIdLst>
    <p:sldId id="256" r:id="rId1"/>
  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000"/>
</p:presentation>"#,
            )
            .unwrap();

            zip.start_file("ppt/_rels/presentation.xml.rels", opts)
                .unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Target="slides/slide1.xml"/>
</Relationships>"#,
            )
            .unwrap();

            zip.start_file("ppt/slides/slide1.xml", opts).unwrap();
            zip.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"
       xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
       xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="112233"/></a:solidFill></p:bgPr></p:bg>
    <p:spTree>
      <p:sp>
        <p:spPr>
          <a:xfrm><a:off x="1219200" y="685800"/><a:ext cx="9753600" cy="2057400"/></a:xfrm>
        </p:spPr>
        <p:txBody>
          <a:p><a:pPr algn="ctr"/><a:r><a:rPr b="1" sz="4400"/><a:t>Hello</a:t></a:r></a:p>
          <a:p><a:r><a:t>Worship</a:t></a:r></a:p>
        </p:txBody>
      </p:sp>
    </p:spTree>
  </p:cSld>
</p:sld>"#,
            )
            .unwrap();

            zip.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn imports_pptx_text_bounds_and_background_color() {
        let bytes = build_minimal_pptx();
        let result = import_pptx_reader("Sample Deck", Cursor::new(bytes)).unwrap();

        assert_eq!(result.doc.title(), "Sample Deck");
        assert_eq!(result.doc.source(), PresentationSource::Pptx);
        assert_eq!(result.doc.slides().len(), 1);

        let slide = &result.doc.slides()[0];
        assert_eq!(
            slide.background_color,
            Some(Rgb::from_rgb8(0x11, 0x22, 0x33))
        );
        assert_eq!(slide.elements.len(), 1);

        match &slide.elements[0] {
            SlideElement::Text {
                text,
                bounds,
                style,
                ..
            } => {
                assert_eq!(text.as_ref(), "Hello\nWorship");
                assert!((bounds.x - 0.1).abs() < 0.01);
                assert!((bounds.y - 0.1).abs() < 0.01);
                assert_eq!(style.font_weight, Some(FontWeight::Bold));
                assert_eq!(style.align_x, Some(TextAlign::Center));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn resolve_rel_path_rejects_traversal_outside_root() {
        assert_eq!(
            resolve_rel_path("ppt/slides", "../media/image1.png"),
            Some("ppt/media/image1.png".to_owned())
        );
        assert_eq!(
            resolve_rel_path("ppt/slides", "../../../../etc/passwd"),
            None
        );
        assert_eq!(resolve_rel_path("ppt/slides", "/../../etc/passwd"), None);
    }

    #[test]
    fn rejects_legacy_ole2_ppt_header() {
        let path = std::env::temp_dir().join(format!("sdw-legacy-{}.ppt", std::process::id()));
        std::fs::write(&path, [0xD0, 0xCF, 0x11, 0xE0, 0x00, 0x00]).unwrap();
        let err = import_pptx(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(matches!(err, MediaError::UnsupportedLegacyPpt));
    }
}
