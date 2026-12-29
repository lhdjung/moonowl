//! A page's blocks set as lines of text in the reader's font, for the text
//! view. Parley, which Blitz lays the interface out with too, breaks the
//! lines and shapes the letters. What comes out is a [`Flow`], which says
//! where each letter is, and the glyphs to draw.

use std::borrow::Cow;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

use blitz_dom::FontContext;
use parley::fontique::{FamilyInfo, FontInfo, FontInfoOverride};
use parley::setting::Tag;
use parley::style::{
    FontFamily, FontFamilyName, FontStyle, FontVariation, FontVariations, FontWeight, GenericFamily,
};
use parley::{
    Alignment, AlignmentOptions, FontData, InlineBox, InlineBoxKind, LayoutContext, LineHeight,
    PositionedLayoutItem, StyleProperty, VerticalAlign,
};
use skrifa::raw::{FontRef, TableProvider};

use crate::blocks::{Block, Kind, Page, LOWERED, PRINTED, RAISED};
use crate::flow::{Flow, Line, Picture, Placed};
use crate::render::{Cell, Rect, Set};

/// How the reader has the text set. See Settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    /// A font family by name, or nothing for the system's own.
    pub font: String,
    /// The size of the text, in CSS pixels.
    pub size: f64,
    /// The height of a line, in sizes.
    pub spacing: f64,
    /// The width of the column, in CSS pixels.
    pub width: f64,
    /// Whether every line but a paragraph's last is as wide as the column.
    pub justified: bool,
    /// How far the reader has turned the pages, in degrees. Pictures are
    /// turned with them, and lines stay upright.
    pub turned: u32,
}

/// Glyphs of one font and size on one line.
pub struct Glyphs {
    pub font: FontData,
    pub size: f32,
    pub coords: Vec<i16>,
    pub skew: Option<f32>,
    pub embolden: bool,
    pub baseline: f32,
    pub glyphs: Vec<Glyph>,
}

#[derive(Clone, Copy)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    /// From the baseline.
    pub y: f32,
    /// Its letter in [`Flow::letters`].
    pub letter: u32,
}

/// A page set as text.
pub struct Leaf {
    pub flow: Arc<Flow>,
    pub glyphs: Vec<Glyphs>,
    /// What it was set in, to tell one that is out of date.
    pub style: Style,
}

impl Leaf {
    /// The same lines, `zoom` times as large.
    pub fn scaled(self: &Rc<Leaf>, zoom: f64) -> Rc<Leaf> {
        if zoom == 1.0 {
            return Rc::clone(self);
        }
        let narrow = zoom as f32;
        let larger = |set: &Glyphs| Glyphs {
            font: set.font.clone(),
            coords: set.coords.clone(),
            size: set.size * narrow,
            baseline: set.baseline * narrow,
            glyphs: (set.glyphs.iter())
                .map(|glyph| Glyph {
                    x: glyph.x * narrow,
                    y: glyph.y * narrow,
                    ..*glyph
                })
                .collect(),
            ..*set
        };
        Rc::new(Leaf {
            flow: Arc::new(self.flow.scaled(zoom)),
            glyphs: self.glyphs.iter().map(larger).collect(),
            style: self.style.clone(),
        })
    }
}

/// The same page set again is another leaf, even if it came out the same.
impl PartialEq for Leaf {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.flow, &other.flow)
    }
}

/// The fonts of the machine and Parley's own scratch space. Reading them is
/// slow enough to be done once, off the window's thread.
pub struct Typesetter {
    fonts: FontContext,
    context: LayoutContext<()>,
    /// The family each family chosen is set in. See [`Typesetter::family`].
    families: HashMap<String, Option<String>>,
}

/// The typesetter every window shares.
pub fn shared() -> &'static Mutex<Typesetter> {
    static SHARED: OnceLock<Mutex<Typesetter>> = OnceLock::new();
    SHARED.get_or_init(|| {
        Mutex::new(Typesetter {
            fonts: PINNED.get().map_or_else(FontContext::new, |fonts| fonts()),
            context: LayoutContext::new(),
            families: HashMap::new(),
        })
    })
}

/// The fonts to use in place of the machine's, which the headless harness
/// sets so that a line ends at the same word everywhere.
pub static PINNED: OnceLock<fn() -> FontContext> = OnceLock::new();

/// The font families installed that can be drawn, in the order of their
/// names. Those whose name begins with a dot are the system's own and not
/// meant to be chosen.
pub fn families() -> Vec<String> {
    let mut held = shared().lock().unwrap_or_else(|e| e.into_inner());
    let collection = &mut held.fonts.collection;
    let mut names: Vec<String> = (collection.family_names())
        .filter(|name| !name.starts_with(['.', '@']))
        .map(str::to_string)
        .collect();
    names.retain(|name| (collection.family_by_name(name)).is_some_and(|family| draws(&family)));
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup();
    names
}

/// Whether the renderer can draw a font. It panics over one without a `head`
/// table, which macOS has for pictures of letters alone ("GB18030 Bitmap").
fn drawable(data: &[u8], index: u32) -> bool {
    FontRef::from_index(data, index).is_ok_and(|font| font.head().is_ok())
}

/// The same for a family, by the font it is usually set in.
fn draws(family: &FamilyInfo) -> bool {
    let font = family.default_font();
    font.is_some_and(|font| {
        (font.load(None)).is_some_and(|data| drawable(data.data(), font.index()))
    })
}

/// Whether a font says it is upright although its letters lean.
fn leans(font: &FontInfo, data: &[u8]) -> bool {
    font.style() == FontStyle::Normal
        && (FontRef::from_index(data, font.index()).and_then(|font| font.post()))
            .is_ok_and(|post| post.italic_angle().to_f64() != 0.0)
}

/// The space above a block, in sizes of the text.
fn above(kind: Kind, after: Option<Kind>) -> f64 {
    match (kind, after) {
        (Kind::Heading(_), Some(Kind::Heading(_))) => 0.6,
        (Kind::Heading(1), _) => 1.8,
        (Kind::Heading(_), _) => 1.5,
        (Kind::Picture, _) | (_, Some(Kind::Picture)) => 1.0,
        (Kind::Note, Some(Kind::Note)) => 0.4,
        _ => 0.8,
    }
}

/// How large a block's type is against the text's.
fn size_of(kind: Kind) -> f64 {
    match kind {
        Kind::Heading(1) => 1.5,
        Kind::Heading(_) => 1.18,
        Kind::Caption | Kind::Note => 0.88,
        Kind::Text | Kind::Picture => 1.0,
    }
}

impl Typesetter {
    /// The family to set text in for the one the reader chose, or nothing for
    /// the system's own if it is not installed or cannot be drawn.
    ///
    /// Some fonts, such as GaramondNo8, do not say which of their files is the
    /// italic one, and plain text would be set in whichever comes first. The
    /// angle of the letters tells them apart, so such a family is registered
    /// again with that said, under a name [`families`] leaves out.
    fn family(&mut self, name: &str) -> Option<String> {
        if let Some(known) = self.families.get(name) {
            return known.clone();
        }
        let collection = &mut self.fonts.collection;
        let family = collection.family_by_name(name).filter(draws);
        let used = family.map(|family| {
            let held: Vec<_> = (family.fonts().iter())
                .filter_map(|font| Some((font, font.load(None)?)))
                .collect();
            // Of a file with several fonts in it, all would be registered.
            let alone = held
                .iter()
                .all(|(_, data)| !data.data().starts_with(b"ttcf"));
            if !alone || !held.iter().any(|(font, data)| leans(font, data.data())) {
                return name.to_string();
            }
            let told = format!(".{name}");
            for (font, data) in &held {
                let style = match leans(font, data.data()) {
                    true => FontStyle::Italic,
                    false => font.style(),
                };
                let said = FontInfoOverride {
                    family_name: Some(&told),
                    style: Some(style),
                    ..Default::default()
                };
                collection.register_fonts(data.clone(), Some(said));
            }
            told
        });
        self.families.insert(name.to_string(), used.clone());
        used
    }

    pub fn set(&mut self, page: &Page, style: &Style) -> Leaf {
        let mut flow = Flow::default();
        let mut glyphs = Vec::new();
        // The page's pictures are drawn as large as its text is, but no wider
        // than the column.
        let scale = style.size / page.body.clamp(7.0, 14.0);
        let mut top = 0.0;
        let mut after = None;
        // The parts of a scan are in order from the top of the page as it is
        // printed. Turned, that is one of its sides, so it is turned as a whole.
        let scan = page.blocks.iter().all(|block| block.kind == Kind::Picture);
        let whole = (page.blocks.iter().map(|block| block.area))
            .reduce(around)
            .filter(|_| scan && style.turned != 0)
            .map(|area| Block {
                area,
                ..page.blocks[0].clone()
            });
        for block in whole
            .as_ref()
            .map_or(&page.blocks[..], std::slice::from_ref)
        {
            // The first one stands at the margin of its sheet.
            if after.is_some() {
                top += above(block.kind, after) * style.size;
            }
            after = Some(block.kind);
            if block.kind == Kind::Picture {
                let (across, down) = match style.turned % 180 {
                    0 => (block.area.width, block.area.height),
                    _ => (block.area.height, block.area.width),
                };
                let scale = scale.min(style.width / across.max(1.0));
                let (width, height) = (across * scale, down * scale);
                flow.pictures.push(Picture {
                    area: block.area,
                    place: Rect {
                        left: ((style.width - width) / 2.0).max(0.0),
                        top,
                        width,
                        height,
                    },
                    inline: false,
                    turned: style.turned,
                });
                top += height;
            } else {
                top += self.lines(page, block, style, top, &mut flow, &mut glyphs);
            }
        }
        // A page with nothing on it keeps a line, for its number.
        flow.height = top.max(2.0 * style.size).round();
        Leaf {
            flow: Arc::new(flow),
            glyphs,
            style: style.clone(),
        }
    }

    /// Set a block's lines from `top` on. Answers how tall they are.
    fn lines(
        &mut self,
        page: &Page,
        block: &Block,
        style: &Style,
        top: f64,
        flow: &mut Flow,
        glyphs: &mut Vec<Glyphs>,
    ) -> f64 {
        let size = style.size * size_of(block.kind);
        // An item inside another is set in, but never past the middle.
        let inset = (1.5 * style.size * block.depth as f64).min(style.width / 2.0);
        let column = style.width - inset;
        // The text without what is shown as printed, which is a box in the
        // line, and the letter that begins at each of its bytes.
        let mut text = String::new();
        let mut letters: Vec<u32> = Vec::new();
        let mut boxes: Vec<(usize, u32)> = Vec::new();
        for (nth, letter) in block.letters.iter().enumerate() {
            if letter.c == PRINTED {
                boxes.push((text.len(), nth as u32));
            } else {
                text.push(letter.c);
                letters.resize(text.len(), nth as u32);
            }
        }
        let chosen = self.family(&style.font);
        let family: Vec<FontFamilyName> = (chosen.as_deref())
            .map(|name| FontFamilyName::Named(Cow::Borrowed(name)))
            .into_iter()
            .chain([
                FontFamilyName::Generic(GenericFamily::SystemUi),
                FontFamilyName::Generic(GenericFamily::SansSerif),
            ])
            .collect();
        let mut builder = (self.context).ranged_builder(&mut self.fonts, &text, 1.0, false);
        builder.push_default(FontFamily::List(Cow::Borrowed(&family)));
        builder.push_default(StyleProperty::FontSize(size as f32));
        // SF and others are drawn for a size, and Parley leaves theirs at a
        // headline's.
        builder.push_default(StyleProperty::FontVariations(FontVariations::from(
            &[FontVariation::new(Tag::new(b"opsz"), size as f32)][..],
        )));
        builder.push_default(LineHeight::FontSizeRelative(match block.kind {
            Kind::Heading(_) => style.spacing.min(1.3) as f32,
            _ => style.spacing as f32,
        }));
        if matches!(block.kind, Kind::Heading(_)) {
            builder.push_default(FontWeight::BOLD);
        }
        let mut from = 0;
        while from < letters.len() {
            let look = |at: usize| block.letters[letters[at] as usize].look;
            let how = look(from);
            let to = (from..letters.len())
                .find(|&at| look(at) != how)
                .unwrap_or(letters.len());
            if how & Set::BOLD != 0 {
                builder.push(FontWeight::BOLD, from..to);
            }
            if how & Set::ITALIC != 0 {
                builder.push(FontStyle::Italic, from..to);
            }
            if how & Set::MONO != 0 {
                builder.push(FontFamily::from(GenericFamily::Monospace), from..to);
            }
            if how & (RAISED | LOWERED) != 0 {
                let shift = if how & RAISED != 0 { 0.34 } else { -0.14 };
                builder.push(StyleProperty::FontSize(0.7 * size as f32), from..to);
                builder.push(LineHeight::FontSizeRelative(1.0), from..to);
                let shift = VerticalAlign::length((shift * size) as f32);
                builder.push(StyleProperty::VerticalAlign(shift), from..to);
            }
            from = to;
        }
        for (nth, &(index, _)) in boxes.iter().enumerate() {
            let printed = block.printed[nth];
            let scale = (size / printed.size.max(1.0)).min(column / printed.area.width);
            builder.push_inline_box(InlineBox {
                id: nth as u64,
                kind: InlineBoxKind::InFlow,
                index,
                width: (printed.area.width * scale) as f32,
                height: (printed.area.height * scale) as f32,
                baseline: Some(((printed.base - printed.area.top) * scale) as f32),
                vertical_align: VerticalAlign::BASELINE,
            });
        }
        let mut layout: parley::Layout<()> = builder.build(&text);
        layout.break_all_lines(Some(column as f32));
        // What no font has would be an empty box, so the page shows it.
        let missing: Vec<usize> = (layout.lines())
            .flat_map(|line| line.runs())
            .flat_map(|run| {
                (run.clusters())
                    .filter(|cluster| cluster.glyphs().any(|glyph| glyph.id == 0))
                    .map(|cluster| letters[cluster.text_range().start] as usize)
                    .collect::<Vec<_>>()
            })
            .collect();
        if !missing.is_empty() {
            if let Some(block) = page.shown_as_printed(block, &missing) {
                return self.lines(page, &block, style, top, flow, glyphs);
            }
        }
        // A heading is short, and its words would be far apart.
        if style.justified && !matches!(block.kind, Kind::Heading(_)) {
            spread_words(&mut layout, &text, column as f32, LOOSEST * size as f32);
        }

        for line in layout.lines() {
            let metrics = line.metrics();
            let first = flow.letters.len();
            let baseline = top + f64::from(metrics.baseline);
            let mut across = inset as f32 + metrics.inline_min_coord + metrics.offset;
            let mut run_done = None;
            for item in line.items() {
                match item {
                    PositionedLayoutItem::InlineBox(held) => {
                        let printed = block.printed[held.id as usize];
                        let letter = block.letters[boxes[held.id as usize].1 as usize];
                        let left = inset as f32 + held.x;
                        flow.pictures.push(Picture {
                            area: printed.area,
                            place: Rect {
                                left: f64::from(left),
                                top: top + f64::from(held.y),
                                width: f64::from(held.width),
                                height: f64::from(held.height),
                            },
                            inline: true,
                            turned: 0,
                        });
                        flow.letters.push(Placed {
                            at: letter.at,
                            left,
                            width: held.width,
                            cell: Cell::from(printed.area),
                        });
                        across = left + held.width;
                    }
                    // A run comes once for each of its styles, and is taken
                    // whole the first time.
                    PositionedLayoutItem::GlyphRun(part) => {
                        let run = part.run();
                        if run_done.replace(run.index()) == Some(run.index()) {
                            continue;
                        }
                        let held = run.font();
                        let mut set = Glyphs {
                            font: held.font.clone(),
                            size: run.font_size(),
                            coords: (run.normalized_coords().iter())
                                .map(|coord| coord.to_bits())
                                .collect(),
                            skew: held.synthesis.skew(),
                            embolden: held.synthesis.embolden(),
                            baseline: top as f32 + part.baseline(),
                            glyphs: Vec::new(),
                        };
                        for cluster in run.visual_clusters() {
                            let nth = flow.letters.len() as u32;
                            let mut x = across;
                            for glyph in cluster.glyphs() {
                                set.glyphs.push(Glyph {
                                    id: glyph.id,
                                    x: x + glyph.x,
                                    y: glyph.y,
                                    letter: nth,
                                });
                                x += glyph.advance;
                            }
                            let from = letters[cluster.text_range().start] as usize;
                            let at = block.letters[from].at;
                            flow.letters.push(Placed {
                                at,
                                left: across,
                                width: cluster.advance(),
                                cell: page.text.boxes[at as usize],
                            });
                            across += cluster.advance();
                        }
                        // Another font may stand in for letters the chosen one
                        // has not got, and that one has to be drawable as well.
                        if !set.glyphs.is_empty()
                            && drawable(held.font.data.data(), held.font.index)
                        {
                            glyphs.push(set);
                        }
                    }
                }
            }
            let held = first..flow.letters.len();
            // The space a line ends with has no width of its own to show.
            let Some(from) = (flow.letters[held.clone()].iter())
                .filter(|letter| letter.cell.height > 0.0)
                .map(|letter| Rect::from(letter.cell))
                .reduce(around)
            else {
                continue;
            };
            flow.lines.push(Line {
                kind: block.kind,
                top: baseline - 0.98 * size,
                height: 1.28 * size,
                letters: held,
                from,
            });
        }
        f64::from(layout.height())
    }
}

/// How much wider a space may get in a justified line, in sizes of its type.
const LOOSEST: f32 = 0.5;

/// Set the words of every line but a paragraph's last apart until the line is
/// as wide as the column. A line that would have holes in it, as one with few
/// words before a long address, keeps its spaces and ends where it ends.
fn spread_words(layout: &mut parley::Layout<()>, text: &str, column: f32, loosest: f32) {
    let widths: Vec<f32> = (layout.lines())
        .map(|line| {
            let metrics = line.metrics();
            let spaces = text[line.text_range()].trim_end().matches(' ').count();
            // A pixel more than the line takes, so that it is broken there again.
            let own = metrics.advance - metrics.hanging_advance + 1.0;
            match own + loosest * spaces as f32 >= column {
                true => column,
                false => own,
            }
        })
        .collect();
    let mut lines = layout.break_lines();
    lines.state_mut().set_layout_max_advance(column);
    for width in widths {
        lines.state_mut().set_line_max_advance(width);
        lines.break_next();
    }
    lines.break_remaining(column);
    layout.align(Alignment::Justify, AlignmentOptions::default());
}

fn around(a: Rect, b: Rect) -> Rect {
    let (left, top) = (a.left.min(b.left), a.top.min(b.top));
    Rect {
        left,
        top,
        width: (a.left + a.width).max(b.left + b.width) - left,
        height: (a.top + a.height).max(b.top + b.height) - top,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};

    const FONT: &[u8] = include_bytes!("../tests/fonts/DejaVuSans.ttf");

    /// Where the font's table of this name has its entry in the directory.
    fn entry(data: &[u8], table: &[u8; 4]) -> usize {
        let count = usize::from(u16::from_be_bytes([data[4], data[5]]));
        (0..count)
            .map(|nth| 12 + 16 * nth)
            .find(|&at| &data[at..at + 4] == table)
            .expect("the table")
    }

    fn typesetter(fonts: Vec<Vec<u8>>) -> Typesetter {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        for font in fonts {
            let said = FontInfoOverride {
                family_name: Some("Twins"),
                ..Default::default()
            };
            collection.register_fonts(Blob::new(Arc::new(font) as _), Some(said));
        }
        Typesetter {
            fonts: FontContext {
                collection,
                source_cache: SourceCache::new_shared(),
            },
            context: LayoutContext::new(),
            families: HashMap::new(),
        }
    }

    /// The renderer panics over a font without a `head` table, as macOS's
    /// "GB18030 Bitmap" is one, and the app would not open again.
    #[test]
    fn a_font_that_cannot_be_drawn_is_not_used() {
        assert!(drawable(FONT, 0));
        let mut bitmap = FONT.to_vec();
        let at = entry(&bitmap, b"head");
        bitmap[at..at + 4].copy_from_slice(b"bhed");
        assert!(!drawable(&bitmap, 0));
        assert_eq!(typesetter(vec![bitmap]).family("Twins"), None);
        assert_eq!(typesetter(Vec::new()).family("Twins"), None);
    }

    /// A page with one paragraph, whose letters are printed in one line.
    fn page_of(said: &str) -> Page {
        let mut page = Page {
            body: 10.0,
            ..Page::default()
        };
        let mut letters = Vec::new();
        for (at, c) in said.chars().enumerate() {
            page.text.chars.push(c);
            page.text.boxes.push(Cell {
                left: 72.0 + 10.0 * at as f32,
                top: 92.0,
                width: 10.0,
                height: 10.0,
            });
            page.set.push(Set {
                size: 10.0,
                base: 100.0,
                flags: 0,
            });
            letters.push(crate::blocks::Letter {
                c,
                at: at as u32,
                look: 0,
            });
        }
        page.blocks.push(Block {
            kind: Kind::Text,
            area: page.text.boxes[0].into(),
            letters,
            printed: Vec::new(),
            runs: vec![(0, said.chars().count())],
            depth: 0,
        });
        page
    }

    fn style(width: f64, justified: bool) -> Style {
        Style {
            font: "Twins".into(),
            size: 20.0,
            spacing: 1.5,
            width,
            justified,
            turned: 0,
        }
    }

    /// The words of a justified line go apart until it is as wide as the
    /// column, unless there would be holes in it. The lines hold the words that
    /// they hold without it.
    #[test]
    fn a_line_with_few_words_is_not_pulled_apart() {
        let long = "an_address_as_long_as_this_one";
        let page = page_of(&format!(
            "Some of the lines in here are full of small words, so \
             that it is easy for them to end where the column ends. a b {long} and more."
        ));
        let mut fonts = typesetter(vec![FONT.to_vec()]);
        let [ragged, justified] =
            [false, true].map(|justified| fonts.set(&page, &style(420.0, justified)).flow);
        let held = |flow: &Flow| -> Vec<_> {
            flow.lines.iter().map(|line| line.letters.clone()).collect()
        };
        assert_eq!(held(&ragged), held(&justified));
        let space = |flow: &Flow, nth: usize| {
            (flow.letters[flow.lines[nth].letters.clone()].iter())
                .filter(|letter| page.text.chars[letter.at as usize] == ' ')
                .map(|letter| letter.width)
                .next()
                .expect("a space")
        };
        let ends: Vec<f64> = (justified.text_lines())
            .map(|(_, line)| line.left + line.width)
            .collect();
        assert!(ends[0] > 415.0, "{ends:?}");
        let loose = (0..ends.len() - 1)
            .find(|&nth| ends[nth] < 400.0)
            .expect("the line before the address");
        let wider = space(&justified, loose) - space(&ragged, loose);
        assert!(wider < 0.5, "{wider}");
    }

    /// An item of a list inside another is set in, and its lines are as much
    /// shorter.
    #[test]
    fn an_item_inside_another_is_set_in() {
        let mut page = page_of(&"one word after another ".repeat(12));
        page.blocks[0].depth = 1;
        let flow = (typesetter(vec![FONT.to_vec()]).set(&page, &style(420.0, true))).flow;
        let lines: Vec<Rect> = flow.text_lines().map(|(_, line)| line).collect();
        assert!(lines.len() > 3);
        for line in &lines[..lines.len() - 1] {
            assert_eq!(line.left, 30.0);
            assert!((line.left + line.width - 420.0).abs() < 8.0, "{line:?}");
        }
    }

    /// A letter that no font has is a small picture of the page in its line.
    #[test]
    fn a_letter_the_fonts_do_not_have_is_shown_as_it_is_printed() {
        let said = "one 字 two";
        let page = page_of(said);
        let style = style(600.0, false);
        let leaf = typesetter(vec![FONT.to_vec()]).set(&page, &style);
        let flow = &leaf.flow;
        assert_eq!(flow.letters.len(), said.chars().count());
        assert_eq!(flow.pictures.len(), 1, "one picture, for one letter");
        let shown = flow.pictures[0];
        assert!(shown.inline && (shown.area.left - 111.7).abs() < 0.1);
        assert_eq!(flow.letters[4].at, 4, "which is still the letter it was");
        assert!((leaf.glyphs.iter()).all(|set| set.glyphs.iter().all(|glyph| glyph.id != 0)));
    }

    /// Both files say they are upright, and the leaning one comes first.
    #[test]
    fn a_font_that_leans_is_italic_whatever_it_says() {
        let mut leaning = FONT.to_vec();
        let at = entry(&leaning, b"post") + 8;
        let post = u32::from_be_bytes(leaning[at..at + 4].try_into().unwrap()) as usize;
        leaning[post + 4..post + 8].copy_from_slice(&(-16i32 << 16).to_be_bytes());

        let mut told = typesetter(vec![leaning, FONT.to_vec()]);
        let name = told.family("Twins").expect("a family");
        assert_eq!(name, ".Twins");
        let family = told.fonts.collection.family_by_name(&name).unwrap();
        let styles: Vec<_> = family.fonts().iter().map(|font| font.style()).collect();
        assert_eq!(styles.len(), 2);
        assert!(styles.contains(&FontStyle::Italic) && styles.contains(&FontStyle::Normal));
        // One that is right about itself is used as it is.
        let mut right = typesetter(vec![FONT.to_vec()]);
        assert_eq!(right.family("Twins").as_deref(), Some("Twins"));
    }
}
