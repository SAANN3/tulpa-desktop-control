//! Screenshot-local targets. OCR runs on the original pixels before any JPEG or annotations.
mod tiles;
use crate::geometry::Rect;
use crate::platform::{Shot, Tree};
use crate::action::Analysis;
use serde_json::{json, Value};
use serde::Serialize;
use std::io::Write;
use std::process::{Command, Stdio};

const MAX_WORDS: usize = 160;
const MAX_MARKS: usize = 60;

#[derive(Clone, Copy, Serialize)]
struct Bounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Bounds {
    fn inside(frame: Rect, rect: Rect) -> Option<Self> {
        if rect.width < 1 || rect.height < 1 { return None; }
        let (left, top) = frame.normalized(rect.x, rect.y)?;
        let (right, bottom) = frame.normalized(rect.x.checked_add(rect.width - 1)?, rect.y.checked_add(rect.height - 1)?)?;
        Some(Self { left, top, right, bottom })
    }

    fn center(self) -> (i32, i32) {
        ((self.left + self.right) / 2, (self.top + self.bottom) / 2)
    }

    fn contains(self, (x, y): (i32, i32)) -> bool {
        (self.left..=self.right).contains(&x) && (self.top..=self.bottom).contains(&y)
    }
}

#[derive(Serialize)]
struct Word {
    text: String,
    confidence: u8,
    bounds: Bounds,
}

#[derive(Serialize)]
struct Mark {
    id: usize,
    source: &'static str,
    label: String,
    bounds: Bounds,
}

fn word(line: &str, frame: Rect) -> Option<Word> {
    let mut fields = line.splitn(12, '\t');
    if fields.next()? != "5" { return None; }
    let rect = Rect {
        x: fields.nth(5)?.parse().ok()?, y: fields.next()?.parse().ok()?,
        width: fields.next()?.parse().ok()?, height: fields.next()?.parse().ok()?,
    };
    let confidence: f32 = fields.next()?.parse().ok()?;
    let text = fields.next()?.trim();
    if text.is_empty() || !(0.0..=100.0).contains(&confidence) { return None; }
    Some(Word {
        text: text.chars().take(100).collect(), confidence: confidence.round() as u8,
        bounds: Bounds::inside(frame, rect)?,
    })
}

fn pixels(shot: &Shot) -> Result<image::DynamicImage, String> {
    let (w,h) = image::ImageReader::with_format(std::io::Cursor::new(&shot.png), image::ImageFormat::Png)
        .into_dimensions().map_err(|_| "invalid screenshot")?;
    if u64::from(w) * u64::from(h) > 3840 * 2160 || w > 8000 || h > 8000 {
        return Err("select a smaller region for analysis".into());
    }
    image::load_from_memory_with_format(&shot.png, image::ImageFormat::Png)
        .map_err(|_| "invalid screenshot pixels".into())
}

fn recognize(image: &image::DynamicImage) -> Result<Vec<Word>, String> {
    let (w,h) = (image.width(), image.height());
    // Tiny light glyphs on dark panels often disappear in Tesseract's page segmentation.
    // Send a bounded grayscale PGM through stdin. Keep the original PNG for the model.
    let mut gray = image.to_luma8();
    if w <= 1920 && h <= 1080 {
        gray = image::imageops::resize(&gray, w * 2, h * 2, image::imageops::FilterType::Triangle);
    }
    let (w,h) = gray.dimensions();
    let frame = Rect { x: 0, y: 0, width: w as i32, height: h as i32 };
    let mut samples = gray.into_raw();
    if samples.iter().filter(|&&v| v < 128).count() > samples.len() / 2 {
        for v in &mut samples { *v = if *v > 150 { 0 } else { 255 }; }
    }
    let mut child = Command::new("timeout")
        .args(["-k", "1", "5", "tesseract", "stdin", "stdout", "-l", "eng+rus", "--psm", "11", "-c", "tessedit_create_tsv=1"])
        .env("OMP_THREAD_LIMIT", "2")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().map_err(|_| "OCR needs timeout and Tesseract on the host")?;
    // Drain stdout while writing the image so neither end can block on a full pipe.
    let mut input = child.stdin.take().ok_or("OCR stdin unavailable")?;
    let output = std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            write!(input, "P5\n{w} {h}\n255\n")?;
            input.write_all(&samples)
        });
        let result = child.wait_with_output();
        let written = writer.join().map_err(|_| std::io::Error::other("OCR pipe failed"))?;
        if result.as_ref().is_ok_and(|out| out.status.success()) { written?; }
        result
    }).map_err(|_| "cannot read OCR output")?;
    if output.status.code() == Some(124) { return Err("OCR timed out; use a smaller crop".into()); }
    if !output.status.success() { return Err("OCR failed; check Tesseract and language data on the host".into()); }
    Ok(String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| word(line, frame))
        .take(MAX_WORDS + 1).collect())
}

fn collect(tree: Option<Tree>, crop: Rect, tiles: Vec<(Bounds, &str)>, words: &[Word]) -> Vec<Mark> {
    let mut marks = Vec::<Mark>::new();
    if let Some(tree) = tree {
        for node in tree.nodes {
            if crate::is_secret(&node.role) || matches!(node.role.as_str(), "window" | "dialog" | "frame") { continue; }
            if !node.editable && !node.actions.iter().any(|a| matches!(a.as_str(), "click" | "press" | "activate")) { continue; }
            let Some(bounds) = Bounds::inside(crop, node.rect) else { continue };
            if marks.iter().any(|m| m.bounds.center() == bounds.center()) { continue; }
            let name = if node.name.is_empty() { node.role } else { node.name };
            marks.push(Mark { id: marks.len()+1, source: "atspi", label: name.chars().take(100).collect(), bounds });
            if marks.len() == MAX_MARKS { return marks; }
        }
    }
    // Reserve targets for complete objects before adding labels printed on them.
    for (bounds, label) in tiles {
        if marks.iter().any(|m| m.bounds.contains(bounds.center())) { continue; }
        marks.push(Mark { id: marks.len()+1, source: "tile", label: label.into(), bounds });
        if marks.len() == MAX_MARKS { return marks; }
    }
    for w in words {
        if w.confidence < 45 || marks.iter().any(|m| m.bounds.contains(w.bounds.center())) { continue; }
        marks.push(Mark { id: marks.len()+1, source: "ocr", label: w.text.clone(), bounds: w.bounds });
        if marks.len() == MAX_MARKS { break; }
    }
    marks
}

pub(super) fn analyze(
    shot: &Shot, crop: Rect, options: Analysis, metadata: &mut Value,
    cursor: Option<(i32, i32)>, inspect: impl FnOnce() -> Option<Tree>,
) -> Vec<(i32, i32)> {
    if !options.ocr && !options.marks && !options.tiles { return Vec::new(); }
    let image = pixels(shot);
    let mut words = Vec::new();
    if options.ocr {
        match image.as_ref().map_err(Clone::clone).and_then(recognize) {
            Ok(found) => words = found,
            Err(error) => metadata["ocr_error"] = json!(error),
        }
    }
    if words.len() > MAX_WORDS {
        metadata["ocr_truncated"] = json!(true);
        words.truncate(MAX_WORDS);
    }
    if options.ocr { metadata["words"] = json!(words); }
    if !options.marks && !options.tiles { return Vec::new(); }
    let mut tiles = Vec::new();
    if options.tiles {
        match image {
            Ok(image) => tiles = tiles::detect(&image.into_rgb8()),
            Err(e) => metadata["tiles_error"] = json!(e),
        }
    }
    let tree = if options.marks { inspect() } else { None };
    let marks = collect(tree, crop, tiles, if options.marks { &words } else { &[] });
    if let Some((x, y)) = cursor {
        let ids: Vec<_> = marks.iter().filter(|mark| mark.bounds.contains((x, y)))
            .map(|mark| mark.id).collect();
        metadata["cursor"]["inside_marks"] = json!(ids);
    }
    metadata["marks"] = json!(marks);
    marks.iter().map(|m| m.bounds.center()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;

    #[test]
    fn tile_labels_do_not_get_a_second_target() {
        let bounds = Bounds { left: 100, top: 200, right: 180, bottom: 300 };
        let words = [Word { text: "7".into(), confidence: 99, bounds }];
        let marks = collect(None, Rect { x: 0, y: 0, width: 500, height: 500 }, vec![(bounds, "tile")], &words);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].source, "tile");
    }

    #[test]
    fn word_boxes_are_local_to_the_ocr_buffer() {
        let rect = Rect { x: 0, y: 0, width: 201, height: 101 };
        let row = "5\t1\t1\t1\t1\t1\t20\t20\t41\t11\t81.7\tSettings";
        let item = word(row, rect).unwrap();
        assert_eq!(item.bounds.center(), (200, 250));
        assert_eq!(item.confidence, 82);
        assert!(word(row, Rect { width: 50, ..rect }).is_none());
        assert!(word("5\tbroken", rect).is_none());
    }

    #[test]
    fn crop_excludes_passwords_partial_controls_and_duplicate_text() {
        let tree = crate::Fake::new().inspect("0xfixture", 4).unwrap();
        let crop = Rect { x: 100, y: 160, width: 301, height: 201 };
        let words = [
            Word { text: "Submit".into(), confidence: 90, bounds: Bounds { left: 100, right: 200, top: 180, bottom: 220 } },
            Word { text: "Canvas".into(), confidence: 91, bounds: Bounds { left: 700, right: 800, top: 550, bottom: 600 } },
        ];
        let marks = collect(Some(tree), crop, vec![], &words);
        assert_eq!(marks.len(), 2);
        assert_eq!(marks[0].source, "atspi");
        assert_eq!(marks[0].label, "Submit");
        assert_eq!(marks[1].source, "ocr");
        assert_eq!(marks[1].label, "Canvas");
    }
}
