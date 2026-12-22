//! The settings menu's panel (`larp_hle::settings`): a sheet at the right of
//! the picture, so the game stays in view while a setting changes. Its text
//! is drawn by GDI in Segoe UI, which Windows completes with its own fonts
//! for the alphabets that one does not have, and shapes Arabic.
//!
//! Lengths are in ems of the menu's text, whose size follows the output's
//! height. Where each control was drawn is kept for the mouse ([`hit`]).

use std::sync::{Mutex, PoisonError};

use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::*;

use super::{Picture, Tone, blend, palette, tone};

/// Rows of settings shown at once; the notice and the way back take one each.
pub const ROWS: usize = 9;

const WIDTH: f32 = 38.3;
const MARGIN: f32 = 1.83;
const HEAD: f32 = 3.0;
const TABS: f32 = 2.7;
const ROW: f32 = 2.5;
const DETAIL: f32 = 9.0;
const BANNER: f32 = 2.2;
const HINTS: f32 = 2.6;
const HEIGHT: f32 = HEAD + TABS + 0.8 + ROW * ROWS as f32 + DETAIL + BANNER + HINTS;
/// From the sheet's edge to its text, and to the selected row's ground.
const TEXT: f32 = 1.4;
const GROUND: f32 = 0.7;
const ARROW: f32 = 1.8;
const CHOICE: f32 = 9.5;
const BAR: f32 = 7.5;
const NUMBER: f32 = 6.0;

/// What a row does when it is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Left and right change its value.
    Value,
    /// It opens a list.
    Open,
    /// It asks for a key, or acts.
    Press,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub value: String,
    /// The value's place on a track, 0 to 1.
    pub mark: Option<f32>,
    /// A word beside the value ("on restart").
    pub side: String,
    /// It belongs to the row above it.
    pub child: bool,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub title: String,
    pub saved: String,
    pub tabs: Vec<String>,
    pub tab: usize,
    /// A warning over the rows.
    pub notice: String,
    /// The open list's name; the way back is drawn before it.
    pub back: String,
    /// The rows in view, and which of them is selected.
    pub items: Vec<Item>,
    pub selected: usize,
    /// The part of the whole list in view, when not all of it is.
    pub view: Option<(f32, f32)>,
    pub name: String,
    pub text: String,
    pub foot: String,
    pub foot_tone: Tone,
    pub banner: String,
    pub hints: Vec<(String, String)>,
    /// Laid out from the right (Arabic).
    pub rtl: bool,
}

/// What the pointer is on. Rows count from the first one in view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hit {
    Tab(usize),
    Back,
    Row(usize),
    Less(usize),
    More(usize),
    /// On a row's track, at this part of it.
    Track(usize, f32),
}

type Area = ([f32; 4], Hit);
/// The areas of the sheet last drawn, in parts of the output.
static AREAS: Mutex<Vec<Area>> = Mutex::new(Vec::new());

/// What is drawn at `at` (parts of the client area, from its top left).
pub fn hit(at: [f32; 2]) -> Option<Hit> {
    find(&AREAS.lock().unwrap_or_else(PoisonError::into_inner), at)
}

/// Where `x` is on the track of the row `slot`, also outside of it: a drag
/// goes on past its ends.
pub fn along(slot: usize, x: f32) -> Option<f32> {
    let areas = AREAS.lock().unwrap_or_else(PoisonError::into_inner);
    areas.iter().find_map(|&([x0, _, x1, _], hit)| {
        matches!(hit, Hit::Track(s, _) if s == slot).then(|| ((x - x0) / (x1 - x0)).clamp(0.0, 1.0))
    })
}

fn find(areas: &[Area], [x, y]: [f32; 2]) -> Option<Hit> {
    // The controls of a row come after it.
    areas.iter().rev().find(|([x0, y0, x1, y1], _)| (*x0..*x1).contains(&x) && (*y0..*y1).contains(&y)).map(
        |&([x0, _, x1, _], hit)| match hit {
            Hit::Track(slot, _) => Hit::Track(slot, (x - x0) / (x1 - x0)),
            hit => hit,
        },
    )
}

/// Keeps the areas of the sheet now in the picture.
pub(super) fn drawn(areas: Vec<Area>) {
    *AREAS.lock().unwrap_or_else(PoisonError::into_inner) = areas;
}

/// Pixels of an em on an output; none where the text could not be read. The
/// sheet leaves a quarter of the output's height to the game, less where its
/// text would become too small.
fn em(width: u32, height: u32) -> Option<f32> {
    const SHARE: f32 = 0.75;
    const SMALLEST: f32 = 14.0;
    let whole = (height as f32 / (HEIGHT + 2.0 * MARGIN)).min(width as f32 / (WIDTH + 2.0 * MARGIN));
    (whole >= 8.0).then_some((whole * SHARE).max(whole.min(SMALLEST)))
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Face {
    Body,
    Strong,
    Small,
    Title,
    /// The performance panel's frame rate.
    Big,
}

/// [`Face::Big`]'s size in ems.
pub(super) const BIG: f32 = 2.3;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Align {
    Start,
    Middle,
    End,
}

/// A GDI surface the size of the panel drawn, white text on black: how white a
/// pixel is says how much of it the text covers.
pub(super) struct Pen {
    dc: HDC,
    bitmap: HBITMAP,
    was: HGDIOBJ,
    bits: *mut u32,
    fonts: [HFONT; 5],
    width: i32,
    height: i32,
    pub(super) rtl: bool,
}

impl Pen {
    pub(super) fn new(width: u32, height: u32, em: f32, rtl: bool) -> Option<Pen> {
        let (width, height) = (width as i32, height as i32);
        // SAFETY: plain GDI calls on a memory surface this value owns. The
        // header describes a top-down bitmap of 32 bits a pixel, whose bits
        // live as long as the bitmap. Every failure frees what was made.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = BI_RGB;
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let was = SelectObject(dc, bitmap);
            SetTextColor(dc, 0x00FF_FFFF);
            SetBkMode(dc, TRANSPARENT as _);
            let family: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let font = |size: f32, weight: i32| {
                CreateFontW(
                    -((em * size).round() as i32),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as _,
                    OUT_DEFAULT_PRECIS as _,
                    CLIP_DEFAULT_PRECIS as _,
                    ANTIALIASED_QUALITY as _,
                    0,
                    family.as_ptr(),
                )
            };
            let fonts = [font(1.0, 400), font(1.05, 600), font(0.9, 400), font(1.35, 600), font(BIG, 600)];
            Some(Pen { dc, bitmap, was, bits: bits.cast(), fonts, width, height, rtl })
        }
    }

    fn flags(&self, text: &[u16], align: Align, lines: bool) -> u32 {
        // A figure and its unit ("34.0 ms") keep their order.
        let arabic = text.iter().any(|c| (0x0590..0x0900).contains(c));
        let start = if self.rtl { DT_RIGHT } else { DT_LEFT };
        let end = if self.rtl { DT_LEFT } else { DT_RIGHT };
        let side = match align {
            Align::Start => start,
            Align::Middle => DT_CENTER,
            Align::End => end,
        };
        let fit = if lines { DT_WORDBREAK | DT_EDITCONTROL } else { DT_SINGLELINE | DT_VCENTER };
        side | fit | DT_END_ELLIPSIS | DT_NOPREFIX | if self.rtl && arabic { DT_RTLREADING } else { 0 }
    }

    /// How wide `text` is on one line.
    pub(super) fn width(&self, text: &str, face: Face) -> f32 {
        // DrawTextW reads the pointer even for no characters, and an empty
        // vector's points nowhere.
        if text.is_empty() {
            return 0.0;
        }
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        // SAFETY: a font and a surface of this value; the text's own length.
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            DrawTextW(self.dc, text.as_ptr(), text.len() as i32, &mut rect, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        }
        (rect.right - rect.left) as f32
    }

    /// Lays `text` over `pixels` in `area` (left, top, right, bottom).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw(&self, pixels: &mut [[u8; 3]], area: [f32; 4], text: &str, face: Face, colour: [u8; 3], align: Align, lines: bool) {
        let text: Vec<u16> = text.encode_utf16().collect();
        let [left, top, right, bottom] = area.map(|v| v.round() as i32);
        let mut rect = RECT {
            left: left.clamp(0, self.width),
            top: top.clamp(0, self.height),
            right: right.clamp(0, self.width),
            bottom: bottom.clamp(0, self.height),
        };
        let area = rect;
        if text.is_empty() || rect.left >= rect.right || rect.top >= rect.bottom {
            return;
        }
        // SAFETY: as `width`. Text is clipped to the rectangle, which lies
        // on the surface, and GDI has finished before its bits are read.
        unsafe {
            SelectObject(self.dc, self.fonts[face as usize]);
            DrawTextW(self.dc, text.as_ptr(), text.len() as i32, &mut rect, self.flags(&text, align, lines));
            let _ = GdiFlush();
            for y in area.top..area.bottom {
                for x in area.left..area.right {
                    let at = (y * self.width + x) as usize;
                    let bits = self.bits.add(at);
                    let cover = *bits & 0xFF;
                    if cover != 0 {
                        pixels[at] = blend(pixels[at], colour, cover as f32 / 255.0);
                        *bits = 0;
                    }
                }
            }
        }
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        // SAFETY: the objects `new` made, none of them selected any more.
        unsafe {
            SelectObject(self.dc, self.was);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
            for font in self.fonts {
                DeleteObject(font);
            }
        }
    }
}

/// The sheet's pixels with the lengths still in ems.
struct Canvas {
    pen: Pen,
    picture: Picture,
    em: f32,
    /// The sheet's place on the output, and the output, in pixels.
    origin: [f32; 2],
    output: [f32; 2],
    areas: Vec<Area>,
}

impl Canvas {
    /// The area as it is on the sheet: mirrored for a script from the right.
    fn place(&self, [x0, y0, x1, y1]: [f32; 4]) -> [f32; 4] {
        if self.pen.rtl { [WIDTH - x1, y0, WIDTH - x0, y1] } else { [x0, y0, x1, y1] }
    }

    fn fill_at(&mut self, area: [f32; 4], colour: [u8; 3]) {
        let [x0, y0, x1, y1] = area.map(|v| (v * self.em).round().max(0.0) as u32);
        let (w, h) = (self.picture.width, self.picture.height);
        // A line stays one at every size.
        let (x1, y1) = (x1.max(x0 + 1).min(w), y1.max(y0 + 1).min(h));
        for y in y0..y1 {
            let row = (y * w) as usize;
            if x0 < x1 {
                self.picture.pixels[row + x0 as usize..row + x1 as usize].fill(colour);
            }
        }
    }

    fn fill(&mut self, area: [f32; 4], colour: [u8; 3]) {
        self.fill_at(self.place(area), colour);
    }

    fn text_at(&mut self, area: [f32; 4], text: &str, face: Face, colour: [u8; 3], align: Align) {
        self.pen.draw(&mut self.picture.pixels, area.map(|v| v * self.em), text, face, colour, align, false);
    }

    fn text(&mut self, area: [f32; 4], text: &str, face: Face, colour: [u8; 3], align: Align) {
        self.text_at(self.place(area), text, face, colour, align);
    }

    fn width(&self, text: &str, face: Face) -> f32 {
        // A pixel over: GDI measures without the overhang of the last glyph.
        (self.pen.width(text, face) + 2.0) / self.em
    }

    fn area_at(&mut self, area: [f32; 4], hit: Hit) {
        let [x0, y0, x1, y1] = area.map(|v| v * self.em);
        let ([ox, oy], [w, h]) = (self.origin, self.output);
        self.areas.push(([(ox + x0) / w, (oy + y0) / h, (ox + x1) / w, (oy + y1) / h], hit));
    }

    fn item(&mut self, item: &Item, slot: usize, y: f32, selected: bool) {
        let p = palette();
        let ground = [GROUND, y, WIDTH - GROUND, y + ROW];
        if selected {
            self.fill(ground, p.selected_band());
            self.fill([GROUND, y, GROUND + 0.16, y + ROW], p.accent);
        }
        self.area_at(self.place(ground), Hit::Row(slot));
        let ink = if selected { p.fg } else { p.text() };
        let end = WIDTH - TEXT + 0.3;
        let wide = match (item.kind, item.mark) {
            (Kind::Open, _) => ARROW,
            (_, Some(_)) => 2.0 * ARROW + BAR + NUMBER,
            _ => 2.0 * ARROW + CHOICE,
        };
        // Inside the value everything keeps its side: left is always less.
        let [x0, _, x1, _] = self.place([end - wide, y, end, y + ROW]);
        let mut name_end = end - wide;
        match item.kind {
            Kind::Open => {
                let sign = if self.pen.rtl { "‹" } else { "›" };
                self.text_at([x0, y, x1, y + ROW], sign, Face::Strong, p.fg_muted, Align::Middle);
            }
            Kind::Press => self.text_at([x0, y, x1, y + ROW], &item.value, Face::Body, ink, Align::Middle),
            Kind::Value => {
                if selected {
                    self.text_at([x0, y, x0 + ARROW, y + ROW], "‹", Face::Strong, p.accent, Align::Middle);
                    self.text_at([x1 - ARROW, y, x1, y + ROW], "›", Face::Strong, p.accent, Align::Middle);
                }
                self.area_at([x0, y, x0 + ARROW, y + ROW], Hit::Less(slot));
                self.area_at([x1 - ARROW, y, x1, y + ROW], Hit::More(slot));
                let from = x0 + ARROW;
                if let Some(mark) = item.mark {
                    let mid = y + ROW / 2.0;
                    self.fill_at([from, mid - 0.13, from + BAR, mid + 0.13], p.border_strong);
                    if mark > 0.0 {
                        self.fill_at([from, mid - 0.13, from + BAR * mark.min(1.0), mid + 0.13], p.accent);
                    }
                    self.area_at([from, y, from + BAR, y + ROW], Hit::Track(slot, 0.0));
                    let number = [from + BAR + 0.2, y, from + BAR + NUMBER, y + ROW];
                    self.text_at(number, &item.value, Face::Body, ink, Align::Middle);
                } else {
                    self.text_at([from, y, from + CHOICE, y + ROW], &item.value, Face::Body, ink, Align::Middle);
                }
            }
        }
        if !item.side.is_empty() {
            let wide = self.width(&item.side, Face::Small);
            self.text([name_end - wide, y, name_end, y + ROW], &item.side, Face::Small, p.warn, Align::End);
            name_end -= wide;
        }
        let start = TEXT + if item.child { 1.4 } else { 0.0 };
        self.text([start, y, name_end - 0.4, y + ROW], &item.name, Face::Body, ink, Align::Start);
    }
}

/// The sheet drawn for an output, its distance from the output's right edge,
/// and its controls. `None` where it does not fit or GDI fails.
pub(super) fn raster(sheet: &Sheet, width: u32, height: u32) -> Option<(Picture, u32, Vec<Area>)> {
    let em = em(width, height)?;
    let p = palette();
    let px = |v: f32| (v * em).floor() as u32;
    let (w, h, inset) = (px(WIDTH), px(HEIGHT), px(MARGIN));
    let mut c = Canvas {
        pen: Pen::new(w, h, em, sheet.rtl)?,
        picture: Picture { width: w, height: h, pixels: vec![p.bg; (w * h) as usize] },
        em,
        origin: [(width - w - inset) as f32, ((height - h) / 2) as f32],
        output: [width as f32, height as f32],
        areas: Vec::new(),
    };
    let inner = [TEXT, WIDTH - TEXT];

    // Head and tabs.
    let saved = c.width(&sheet.saved, Face::Small);
    c.text([inner[1] - saved, 0.2, inner[1], HEAD], &sheet.saved, Face::Small, p.fg_muted, Align::End);
    c.text([inner[0], 0.2, inner[1] - saved - 1.0, HEAD], &sheet.title, Face::Title, p.fg, Align::Start);
    let bottom = HEAD + TABS;
    c.fill([0.0, bottom - 0.05, WIDTH, bottom], p.border);
    // Every tab has its name whole while they fit, else they share the width.
    let names: Vec<f32> = sheet.tabs.iter().map(|t| c.width(t, Face::Strong)).collect();
    let room = WIDTH - 2.0 * GROUND;
    let all: f32 = names.iter().sum();
    let gap = ((room - all) / names.len().max(1) as f32).clamp(0.3, 1.4);
    let shrink = ((room - gap * names.len() as f32) / all).min(1.0);
    let mut x = GROUND;
    for (i, (name, wide)) in sheet.tabs.iter().zip(names).enumerate() {
        let next = x + wide * shrink + gap;
        let on = i == sheet.tab;
        let (face, colour) = if on { (Face::Strong, p.fg) } else { (Face::Body, p.fg_muted) };
        c.text([x + gap / 2.0, HEAD, next - gap / 2.0, bottom - 0.2], name, face, colour, Align::Middle);
        if on {
            c.fill([x, bottom - 0.2, next, bottom], p.accent);
        }
        c.area_at(c.place([x, HEAD, next, bottom]), Hit::Tab(i));
        x = next;
    }

    // The rows.
    let mut y = bottom + 0.4;
    let list = y;
    if !sheet.notice.is_empty() {
        c.text([inner[0], y, inner[1], y + ROW], &sheet.notice, Face::Small, p.warn, Align::Start);
        y += ROW;
    }
    if !sheet.back.is_empty() {
        let sign = if sheet.rtl { "›" } else { "‹" };
        c.text([inner[0], y, inner[1], y + ROW], &format!("{sign}  {}", sheet.back), Face::Strong, p.fg, Align::Start);
        c.area_at(c.place([GROUND, y, WIDTH - GROUND, y + ROW]), Hit::Back);
        y += ROW;
    }
    let first = y;
    for (slot, item) in sheet.items.iter().enumerate() {
        c.item(item, slot, y, slot == sheet.selected);
        y += ROW;
    }
    let end = list + ROW * ROWS as f32;
    if let Some((from, to)) = sheet.view {
        let tall = end - first;
        c.fill([WIDTH - 0.45, first, WIDTH - 0.25, end], p.surface);
        c.fill([WIDTH - 0.45, first + tall * from, WIDTH - 0.25, first + tall * to], p.border_strong);
    }

    // What the selected one does.
    let detail = end + 0.4;
    let under = detail + DETAIL;
    c.fill([0.0, detail, WIDTH, under + BANNER], p.bg_elevated);
    c.fill([0.0, detail, WIDTH, detail + 0.05], p.border);
    c.text([inner[0], detail + 0.6, inner[1], detail + 2.2], &sheet.name, Face::Strong, p.fg, Align::Start);
    let area = c.place([inner[0], detail + 2.35, inner[1], detail + 6.6]).map(|v| v * em);
    c.pen.draw(&mut c.picture.pixels, area, &sheet.text, Face::Body, p.text(), Align::Start, true);
    c.text([inner[0], detail + 6.9, inner[1], detail + 8.6], &sheet.foot, Face::Small, tone(sheet.foot_tone), Align::Start);
    if !sheet.banner.is_empty() {
        c.fill([0.0, under, WIDTH, under + BANNER], blend(p.bg, p.warn, 0.2));
        c.text([inner[0], under, inner[1], under + BANNER], &sheet.banner, Face::Body, p.warn, Align::Start);
    }

    // The keys.
    let keys = under + BANNER;
    c.fill([0.0, keys, WIDTH, keys + 0.05], p.border);
    let sizes: Vec<(f32, f32)> =
        sheet.hints.iter().map(|(k, t)| (c.width(k, Face::Small) + 0.7, c.width(t, Face::Small))).collect();
    let used: f32 = sizes.iter().map(|(k, t)| k + 0.4 + t).sum();
    let gap = ((inner[1] - inner[0] - used) / sizes.len().saturating_sub(1).max(1) as f32).clamp(0.4, 1.3);
    let mut x = inner[0];
    for ((key, text), (k, t)) in sheet.hints.iter().zip(sizes) {
        let box_ = [x, keys + 0.55, x + k, HEIGHT - 0.5];
        c.fill(box_, p.border_strong);
        c.fill([box_[0] + 0.05, box_[1] + 0.05, box_[2] - 0.05, box_[3] - 0.05], p.surface);
        c.text(box_, key, Face::Small, p.fg, Align::Middle);
        c.text([x + k + 0.4, box_[1], (x + k + 0.4 + t).min(WIDTH - 0.3), box_[3]], text, Face::Small, p.fg_muted, Align::Start);
        x += k + 0.4 + t + gap;
    }

    let edge = p.border_strong;
    c.fill([0.0, 0.0, WIDTH, 0.05], edge);
    c.fill([0.0, HEIGHT - 0.07, WIDTH, HEIGHT], edge);
    c.fill([0.0, 0.0, 0.05, HEIGHT], edge);
    c.fill([WIDTH - 0.07, 0.0, WIDTH, HEIGHT], edge);
    Some((c.picture, inset, c.areas))
}

/// The sheet over a plain ground as a PNG-less picture for a look at it
/// without the game: `width` x `height` RGB, rows top to bottom.
pub fn picture(sheet: &Sheet, width: u32, height: u32) -> Option<Vec<[u8; 3]>> {
    let (picture, inset, _) = raster(sheet, width, height)?;
    let mut out = vec![[70, 90, 110]; (width * height) as usize];
    let (x, y) = ((width - picture.width - inset) as usize, ((height - picture.height) / 2) as usize);
    let w = picture.width as usize;
    for (row, from) in picture.pixels.chunks_exact(w).enumerate() {
        let at = (y + row) * width as usize + x;
        out[at..at + w].copy_from_slice(from);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet() -> Sheet {
        let item = |name: &str, mark| Item {
            name: name.into(),
            value: "50 %".into(),
            mark,
            side: String::new(),
            child: false,
            kind: Kind::Value,
        };
        Sheet {
            title: "Ajustes".into(),
            saved: "Se guardan solos".into(),
            tabs: vec!["Rendimiento".into(), "Imagen".into()],
            tab: 0,
            notice: String::new(),
            back: String::new(),
            items: vec![item("Tráfico", Some(0.5)), item("Límite", None)],
            selected: 0,
            view: None,
            name: "Tráfico".into(),
            text: "Cuántos coches circulan.".into(),
            foot: String::new(),
            foot_tone: Tone::Dim,
            banner: String::new(),
            hints: vec![("Esc".into(), "Cerrar".into())],
            rtl: false,
        }
    }

    #[test]
    fn the_sheet_fits_every_output_the_launcher_offers() {
        for (w, h) in [(1280, 720), (1280, 800), (1664, 936), (1920, 1080), (2560, 1440), (3440, 1440), (3840, 2400)] {
            let (picture, inset, _) = raster(&sheet(), w, h).unwrap();
            assert!(picture.width + 2 * inset <= w && picture.height + inset <= h, "{w}x{h}");
        }
        assert!(raster(&sheet(), 320, 200).is_none());
    }

    #[test]
    fn accents_and_other_alphabets_have_glyphs_of_their_own() {
        let draw = |name: &str| {
            let mut s = sheet();
            s.items[1].name = name.into();
            raster(&s, 1920, 1080).unwrap().0.pixels
        };
        for (a, b) in [("n", "ñ"), ("a", "á"), ("Ж", "Щ"), ("한", "국"), ("简", "體"), ("ع", "م")] {
            assert_ne!(draw(a), draw(b), "{a} {b}");
        }
    }

    #[test]
    fn the_pointer_finds_what_was_drawn_in_both_directions() {
        for rtl in [false, true] {
            let mut s = sheet();
            s.rtl = rtl;
            let (_, _, areas) = raster(&s, 1920, 1080).unwrap();
            let middle = |want: Hit| {
                let [x0, y0, x1, y1] = areas.iter().find(|(_, h)| *h == want).unwrap().0;
                [(x0 + x1) / 2.0, (y0 + y1) / 2.0]
            };
            for want in [Hit::Tab(0), Hit::Tab(1), Hit::Less(0), Hit::More(0), Hit::Less(1), Hit::More(1)] {
                assert_eq!(find(&areas, middle(want)), Some(want));
            }
            let Some(Hit::Track(0, part)) = find(&areas, middle(Hit::Track(0, 0.0))) else { panic!() };
            assert!((part - 0.5).abs() < 0.01);
            assert!(middle(Hit::Less(0))[0] < middle(Hit::More(0))[0], "less is on the left");
            assert_eq!(find(&areas, [0.01, 0.5]), None);
        }
    }
}
