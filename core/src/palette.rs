//! A theme's colours, resolved, and the shades the chrome derives from them.
//!
//! This is the half of a theme that the renderer and the stylesheet actually
//! use. The other half — the file, its name, its id, saving and deleting it —
//! is [`crate::theme`].
//!
//! A theme on disk is seven optional strings, and a theme being *drawn with* is
//! a fixed set of `[u8; 3]`s with every absent one derived. Resolving happens
//! once, when a theme is chosen, so the recolouring pass and the stylesheet
//! both see numbers rather than text — and a colour the renderer cannot read is
//! caught there rather than at the moment somebody scrolls onto a page.

/// An 8-bit colour. Alpha is dropped on the way in.
pub type Rgb = [u8; 3];

/// A theme's colours, all of them present. `Copy`, because every mounted page
/// holds one and reads it on every paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub text: Rgb,
    pub background: Rgb,
    pub accent: Rgb,
    /// What links are tinted with while the document is recoloured. Absent in
    /// the file means the accent.
    pub link: Rgb,
    /// The ground behind selected text, and the ink on it. Derived from the
    /// accent and from each other respectively, which is what most themes
    /// want and why a five-line theme file is enough.
    pub selection_area: Rgb,
    pub selection_text: Rgb,
    /// The surround the pages stand on: the window either side of the paper,
    /// between pages, and the start screen. `--surround` in the stylesheet.
    /// Absent in the file means the background, a little darker.
    pub surround: Rgb,
    /// The background colour of the menu bar and the sidebar. If the theme
    /// does not set it, they use the theme's background colour. See
    /// [`Palette::on_bars`].
    pub bars: Rgb,
    /// Whether the pages themselves are recoloured, or only the chrome.
    pub recolor: bool,
    /// Whether a pixel that has a colour of its own keeps it. On by default,
    /// and the reason the ramp is HSL rather than a flatten. It is a setting
    /// (`keep_colour`, "Keep colours in pictures") rather than a property of a theme.
    pub keep_colour: bool,
}

/// What is drawn with when a theme names a colour the renderer cannot read, and
/// when there is no theme at all. Black on white is deliberately not any
/// theme's colours: a theme that half works is harder to diagnose than one that
/// plainly did not load.
pub const FALLBACK: Palette = Palette {
    text: [0x00, 0x00, 0x00],
    background: [0xff, 0xff, 0xff],
    accent: [0x3d, 0x6b, 0xb3],
    link: [0x3d, 0x6b, 0xb3],
    selection_area: [0xb4, 0xcd, 0xf0],
    selection_text: [0x00, 0x00, 0x00],
    surround: [0xed, 0xed, 0xed],
    bars: [0xff, 0xff, 0xff],
    recolor: false,
    keep_colour: true,
};

impl Palette {
    /// Whether this theme reads as a dark one, which several of the shades
    /// below branch on. `luminance` is the WCAG relative luminance, not the
    /// ramp's luma.
    pub fn dark(&self) -> bool {
        luminance(self.background) < 0.35
    }

    /// The wash over the reader while a window is up, as a CSS colour with its
    /// alpha in it.
    ///
    /// The *surround* at 62% and not black at anything: a black scrim over a
    /// light theme reads as the application having been switched off, and over
    /// a warm one it takes the warmth out. Written from here rather than in the
    /// sheet because `color-mix` is not something this renderer has and
    /// `rgba()` is.
    pub fn scrim(&self) -> String {
        let [r, g, b] = self.surround;
        format!("rgba({r}, {g}, {b}, 0.62)")
    }

    /// What floats: a menu, the sidebar, the settings window. `--surface`.
    ///
    /// **Unrounded**, because three of the shades below are mixed *from* it
    /// and rounding happens once, at the end. Rounding at every step would put
    /// `--accent-soft` one level out.
    fn surface_raw(&self) -> Shade {
        blend(
            shade(self.background),
            shade(WHITE),
            if self.dark() { 0.06 } else { 0.55 },
        )
    }

    pub fn surface(&self) -> Rgb {
        solid(self.surface_raw())
    }

    /// A row of one of those under the pointer, and one being pressed.
    pub fn surface_hover(&self) -> Rgb {
        solid(blend(self.surface_raw(), shade(self.text), 0.09))
    }

    pub fn surface_sunk(&self) -> Rgb {
        solid(blend(self.surface_raw(), shade(self.text), 0.055))
    }

    /// A rule or a border, on the background and on the surface alike — the
    /// two are near enough on some dark themes (Solarized Dark's are 1.03:1)
    /// that a flat mix would draw a line on one and nothing on the other.
    pub fn line(&self) -> Rgb {
        let mut amount = if self.dark() { 0.14 } else { 0.17 };
        let seen = |colour| {
            contrast_ratio(colour, self.background).min(contrast_ratio(colour, self.surface()))
        };
        while amount < 0.4 && seen(mix(self.background, self.text, amount)) < 1.2 {
            amount += 0.01;
        }
        mix(self.background, self.text, amount)
    }

    /// The contrast a chrome shade has on the worst of what it is written on:
    /// the background, a menu's surface, and the surround where this palette
    /// writes on it (see [`Palette::inks_surround`]).
    fn worst(&self, colour: Rgb) -> f64 {
        let surround = self.inks_surround().then_some(self.surround);
        [Some(self.background), Some(self.surface()), surround]
            .into_iter()
            .flatten()
            .map(|under| contrast_ratio(colour, under))
            .fold(f64::INFINITY, f64::min)
    }

    /// Whether the ink stands further from the surround than the paper does,
    /// which is whether the theme can be written straight on the surround.
    pub fn inks_surround(&self) -> bool {
        contrast_ratio(self.text, self.surround) >= contrast_ratio(self.background, self.surround)
    }

    /// The theme as what stands on the surround wears it — the start screen,
    /// and the scrollbar beside the pages: itself, or with ink and paper
    /// swapped where the surround is nearer the ink, so a light theme on a
    /// dark surround writes there in its paper. An accent the surround
    /// swallows (Professional's navy on its grey) gives way to the ink, or the
    /// start screen's button is a label with no button around it.
    pub fn on_surround(&self) -> Palette {
        let mut on = *self;
        if !self.inks_surround() {
            (on.text, on.background) = (self.background, self.text);
        }
        if contrast_ratio(on.accent, on.surround) < ACCENT_ON_SURROUND {
            on.accent = on.text;
        }
        on
    }

    /// The palette used for the menu bar and the sidebar. Its background is
    /// the bars colour, so all their shades are derived from that. If the
    /// bars colour is closer to the text colour than to the background
    /// (Professional's dark grey on a light theme), text and background swap.
    /// If the accent has less than 3:1 contrast with the bars, the text colour
    /// replaces it, since there the accent colours icons.
    pub fn on_bars(&self) -> Palette {
        let mut on = *self;
        if self.bars == self.background {
            return on;
        }
        on.background = self.bars;
        if contrast_ratio(self.text, self.bars) < contrast_ratio(self.background, self.bars) {
            on.text = self.background;
        }
        if contrast_ratio(on.accent, self.bars) < 3.0 {
            on.accent = on.text;
        }
        on
    }

    /// How far from the ink towards the paper a shade can go and still read
    /// at `target` on all of it — from `start`, never nearer the ink than
    /// `floor`, so the shades keep their order on a theme whose own ink is low.
    fn readable(&self, start: f64, floor: f64, target: f64) -> f64 {
        let mut amount = start;
        while amount > floor && self.worst(mix(self.text, self.background, amount)) < target {
            amount -= 0.01;
        }
        amount.max(floor)
    }

    /// How far `muted` goes towards the paper. It may come all the way back
    /// to the ink: on Solarized, whose ink is barely 5:1 on its paper, any
    /// shade lighter than the ink left the toolbar's words under 4.5:1.
    fn muted_amount(&self) -> f64 {
        self.readable(0.26, 0.0, 4.5)
    }

    /// The colour the toolbar's own labels are written in — `--text-soft`.
    pub fn muted(&self) -> Rgb {
        mix(self.text, self.background, self.muted_amount())
    }

    /// The quieter one still: the document's name, "of 400", a chord in a
    /// menu. `--text-faint`.
    ///
    /// **Half-way to the paper, unless that cannot be read.** At a flat 0.52
    /// it would be 2.7:1 on Moonowl Light and 1.8:1 on Solarized Light, for
    /// words a reader is meant to read. So it comes back towards the ink until
    /// it reaches 4.5:1 on everything it is written on — the bar for small
    /// text, which is what it is used for: at 3:1 the thumbnail numbers and
    /// the chords on the Keyboard page are hard to make out — and never past
    /// `muted`, the
    /// next shade up. A theme whose own ink is barely that keeps the order of
    /// its shades rather than a readable faint.
    pub fn faint(&self) -> Rgb {
        let amount = self.readable(0.52, self.muted_amount(), 4.5);
        mix(self.text, self.background, amount)
    }

    /// The small print beside a setting — quieter than the label and still
    /// meant to be read, which is why it is only a little quieter. Walked
    /// back to 4.5:1 as [`Palette::faint`] is: at a flat 0.28 it would be 2.2:1 on
    /// Solarized Light, for every explanatory sentence in Settings.
    pub fn note(&self) -> Rgb {
        let amount = self.readable(0.28, self.muted_amount(), 4.5);
        mix(self.text, self.background, amount)
    }

    /// `colour`, moved away from `grounds` — towards white on a dark one, black
    /// on a light one — until it reads at `target` on every one of them, but
    /// only by a nudge. Where a nudge is not enough, the theme's own ink:
    /// **never a colour the theme does not name.** Moved as far as it takes, a
    /// mid-tone theme's accent would come out white and its red brown. Not towards
    /// the theme's ink: an accent nearly as light as the ink gets nowhere by
    /// moving to it.
    fn away_from(&self, colour: Rgb, grounds: &[Rgb], target: f64) -> Rgb {
        let pole = if luminance(grounds[0]) < 0.35 {
            WHITE
        } else {
            BLACK
        };
        let worst = |colour| {
            grounds
                .iter()
                .map(|&under| contrast_ratio(colour, under))
                .fold(f64::INFINITY, f64::min)
        };
        let mut amount: f64 = 0.0;
        while amount < NUDGE && worst(mix(colour, pole, amount)) < target {
            amount += 0.02;
        }
        let nudged = mix(colour, pole, amount.min(NUDGE));
        if worst(nudged) >= target {
            nudged
        } else {
            self.text
        }
    }

    /// The accent as the words on its own tint are written: the selected tab,
    /// the current outline row, a chip that is on. The accent itself fell
    /// under 3:1 on its tint on three shipped themes.
    pub fn accent_ink(&self) -> Rgb {
        self.away_from(self.accent, &[self.accent_soft(), self.bar_accent()], 4.5)
    }

    /// The ground a floating control stands on while what it names is in
    /// force. The accent at a sixth of its strength over the surface, which
    /// is what keeps the accent on top of it legible.
    pub fn accent_soft(&self) -> Rgb {
        solid(blend(
            shade(self.accent),
            self.surface_raw(),
            if self.dark() { 0.8 } else { 0.86 },
        ))
    }

    /// The ink on a filled accent button: white or a near-black of the
    /// accent's own, whichever reads better on it. Choosing white wherever it
    /// reaches 3:1 would leave "Save theme" at 3.7:1 on both Solarized themes.
    pub fn accent_contrast(&self) -> Rgb {
        on_fill(self.accent)
    }

    /// "That worked": a green that reads on this theme's surface, pulled a
    /// little towards the theme's own ink so it belongs to the palette.
    pub fn positive(&self) -> Rgb {
        let green = if self.dark() {
            [0x6c, 0xc0, 0x8b]
        } else {
            [0x3d, 0x8f, 0x5b]
        };
        mix(green, self.text, 0.14)
    }

    /// The red a destructive thing is written in, and the one the cross on
    /// Close turns under the pointer.
    ///
    /// Moved towards the ink where it does not reach 3:1 on the grounds it is
    /// drawn on, such as Glamour's sunk bar, which holds the one destructive
    /// control in the highlight popover.
    pub fn negative(&self) -> Rgb {
        // By the surface it is drawn on rather than by the paper: a mid-tone
        // theme can be dark by its paper and light by its surface, and the
        // dark theme's red darkened to read there would be brown.
        let red = if luminance(self.surface()) < 0.35 {
            [0xd9, 0x63, 0x6b]
        } else {
            [0xb0, 0x2a, 0x37]
        };
        self.away_from(red, &[self.surface(), self.bar_sunk()], 3.0)
    }

    /// The ink on a filled red button, chosen as the accent's is: on a dark
    /// theme's red that is the near-black, which white reaches only 3.5:1 on.
    pub fn negative_contrast(&self) -> Rgb {
        on_fill(self.negative())
    }

    /// The theme as the text view wears it. One that leaves pages as they
    /// are printed gives its text and background here, and the pictures are
    /// recoloured to stand on that background, keeping their own colours.
    pub fn as_text(self) -> Palette {
        match self.recolor {
            true => self,
            false => Palette {
                recolor: true,
                keep_colour: true,
                ..self
            },
        }
    }

    /// What an undrawn page is: the paper, which is the theme's background
    /// where it recolours and the printer's white where it does not.
    pub fn page(&self) -> Rgb {
        if self.recolor {
            self.background
        } else {
            WHITE
        }
    }

    /// **The bar has a family of its own, mixed from the background it
    /// stands on** — the theme's own, even where the pages stay the printer's
    /// white, so Moonowl Light's bar is its warm grey rather than a strip
    /// of paper. A hover, a held-down button and the zoom group come off that
    /// background rather than the surface, or a warm theme gets a cold chip on
    /// a warm bar.
    ///
    /// **A field on the bar is the surround**, the colour around the pages, as
    /// a row of the start screen is the bar's colour on the surround: the pair
    /// of shades the theme already has, where ink mixed into the background
    /// would be a grey on a warm theme. Ink is mixed in where the surround is
    /// not a quiet step from the background: where it cannot be told from it,
    /// or where it is a world away, as a mid-tone theme's derived one is.
    pub fn bar_sunk(&self) -> Rgb {
        if (1.05..=1.4).contains(&contrast_ratio(self.surround, self.background)) {
            self.surround
        } else {
            let amount = if self.dark() { 0.075 } else { 0.055 };
            mix(self.background, self.text, amount)
        }
    }

    /// A hover on the bar: on a light theme the background toasted, a step
    /// deeper in its own hue with colour gained on the way, because darkening
    /// towards black or the ink keeps the colour and reads as grey; on a dark
    /// one a lift towards the ink, because there a hover sunk into the bar
    /// read as black.
    pub fn bar_hover(&self) -> Rgb {
        if self.dark() {
            mix(self.background, self.text, 0.12)
        } else {
            toasted(self.background, 0.045, 0.028)
        }
    }

    /// A rule on the bar, and the edge of what stands on it: further along
    /// the same way again, so a line is the theme's own deeper shade and not
    /// a grey.
    pub fn bar_line(&self) -> Rgb {
        mix(self.background, self.bar_sunk(), 2.2)
    }

    pub fn bar_accent(&self) -> Rgb {
        let amount = if self.dark() { 0.8 } else { 0.86 };
        mix(self.accent, self.background, amount)
    }
}

/// A colour part-way between two others, before anybody has decided what byte
/// it is. See [`Palette::surface_raw`].
type Shade = [f64; 3];

fn shade(colour: Rgb) -> Shade {
    [colour[0] as f64, colour[1] as f64, colour[2] as f64]
}

fn solid(shade: Shade) -> Rgb {
    let byte = |value: f64| value.clamp(0.0, 255.0).round() as u8;
    [byte(shade[0]), byte(shade[1]), byte(shade[2])]
}

fn blend(a: Shade, b: Shade, amount: f64) -> Shade {
    [
        a[0] + (b[0] - a[0]) * amount,
        a[1] + (b[1] - a[1]) * amount,
        a[2] + (b[2] - a[2]) * amount,
    ]
}

/// How far [`Palette::away_from`] moves a colour towards white or black
/// before it gives up on it for the theme's own ink. Glamour's accent, the
/// furthest any shipped theme needs, goes 0.48 of the way.
const NUDGE: f64 = 0.5;

const WHITE: Rgb = [0xff, 0xff, 0xff];
const BLACK: Rgb = [0x00, 0x00, 0x00];

/// WCAG relative luminance, and not the ramp's `luma`.
pub fn luminance(colour: Rgb) -> f64 {
    let channel = |value: u8| {
        let c = value as f64 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(colour[0]) + 0.7152 * channel(colour[1]) + 0.0722 * channel(colour[2])
}

/// What a highlight's colour comes out as on the page under this theme.
///
/// A highlight is written into the document and pdfium paints it, so the
/// recolouring maps it like any other ink: yellow on a dark theme is a
/// mustard. A swatch that shows the colour as written is the picker lying
/// about the page — so anything showing a highlight's colour shows this.
impl Palette {
    /// **And then the words on it made to read, at 7:1, on a recoloured
    /// page.** The words on a mark stay in the theme's ink, as a highlighter
    /// leaves the words it is drawn over, and the mark is moved away from
    /// the ink, towards the paper's side, until the two read at 7:1, or as
    /// well as ink on paper does where that is less. A mid-tone mark is
    /// never turned into a band of the other polarity, dark under paper-
    /// coloured words on a light theme. The page paints both: see
    /// `PageWidget::mark_ramp`.
    ///
    /// **The mark keeps its hue, and stands off the paper.** Its colour is
    /// what the reader chose it to mean, so it takes the hue it was chosen
    /// in, and some of its colour, even where "Keep colours in pictures" is
    /// off and the page's own colours are flattened, and on a near-black
    /// theme, where it is made lighter to have room for it ([`hued`],
    /// [`roomier`]). A pale yellow on Sepia's or Solarized Light's paper comes
    /// out as the paper itself, so a mark too close to the paper is made
    /// more colourful, at the same lightness, until the two are
    /// [`MARK_SEEN`] apart. More colour leaves the words as readable as
    /// they were.
    ///
    /// A page left as it is shows a mark as every other reader does: the
    /// colour in the file, under black words. [`legible`] is what makes those
    /// read.
    pub fn marked(&self, colour: Rgb) -> (Rgb, Rgb) {
        if !self.recolor {
            return (colour, BLACK);
        }
        known((self.text, self.background, colour, true), || {
            self.work_out_mark(colour)
        })
    }

    /// [`Palette::marked`] on a recoloured page, worked out afresh.
    fn work_out_mark(&self, colour: Rgb) -> (Rgb, Rgb) {
        let ground = Palette {
            keep_colour: true,
            ..*self
        }
        .drawn(colour);
        let (paper, ink) = (self.background, self.text);
        let words = ink;
        // Where the ink reads at less than 7:1 on the paper, as on both
        // Solarized themes, the words ask the mark to be as light (or as
        // dark) as the paper itself, and no colour there stands off it. The
        // words then give up a little of their contrast, down to 4.5:1, to
        // make room for the mark.
        let shaped = |ground: Rgb, target: f64| {
            lift(apart(hued(ground, colour).0, paper, false), words, target)
        };
        let mut target = contrast_ratio(paper, ink).min(7.0);
        let mut shown = shaped(
            roomier(lift(ground, words, target), words, target, colour),
            target,
        );
        while distance(shown, paper) < MARK_SEEN && target > 4.5 {
            target = (target - 0.25).max(4.5);
            shown = shaped(lower(ground, words, target), target);
        }
        (shown, words)
    }

    /// The selection pair as the interface paints it, read at 4.5:1 whatever
    /// a theme names: the selected-text colour where it reads on the area,
    /// else whichever of the theme's colours reads best there, and the area
    /// moved away from that ink only as far as it takes. The page draws the
    /// pair as named; this is for words the app itself wrote.
    pub fn selected(&self) -> (Rgb, Rgb) {
        let area = self.selection_area;
        let reads = |ink| contrast_ratio(ink, area);
        let ink = if reads(self.selection_text) >= 4.5 {
            self.selection_text
        } else {
            [self.selection_text, self.text, self.background]
                .into_iter()
                .max_by(|a, b| reads(*a).total_cmp(&reads(*b)))
                .expect("three")
        };
        (lift(area, ink, 4.5), ink)
    }

    /// The ground of [`Palette::marked`]: the colour anything showing a
    /// highlight shows.
    pub fn on_page(&self, colour: Rgb) -> Rgb {
        self.marked(colour).0
    }

    /// A line under or through words, or a box around an area, as the page
    /// shows it: as the recolouring draws it, keeping its hue even where
    /// "Keep colours in pictures" is off, and made more colourful where it
    /// would be lost against the paper. No words lie on it, so it is not
    /// moved away from the ink as a highlight is.
    pub fn line_on_page(&self, colour: Rgb) -> Rgb {
        if !self.recolor {
            return colour;
        }
        let worked_out = || {
            let drawn = Palette {
                keep_colour: true,
                ..*self
            }
            .drawn(colour);
            (apart(drawn, self.background, true), BLACK)
        };
        known((self.text, self.background, colour, false), worked_out).0
    }

    /// [`Palette::on_page`] for a mark under the words, and
    /// [`Palette::line_on_page`] for any other.
    pub fn style_on_page(&self, colour: Rgb, highlight: bool) -> Rgb {
        if highlight {
            self.on_page(colour)
        } else {
            self.line_on_page(colour)
        }
    }

    /// One of a palette's colours as a swatch shows it: as it goes into the
    /// file, and then as it comes out on this theme's page. The text
    /// unchanged where it is no colour at all.
    pub fn mark_shown(&self, text: &str) -> String {
        read_colour(text).map_or_else(|| text.to_string(), |rgb| hex(self.on_page(legible(rgb))))
    }

    /// The colour as pdfium's mark comes out of the recolouring, before the
    /// page lifts it to [`Palette::on_page`].
    pub fn drawn(&self, colour: Rgb) -> Rgb {
        if !self.recolor {
            return colour;
        }
        let mut pixel = [colour[0], colour[1], colour[2], 0xff];
        crate::recolor::recolor_cpu(&mut pixel, self.text, self.background, self.keep_colour);
        [pixel[0], pixel[1], pixel[2]]
    }
}

/// What [`known`] keeps an answer by.
type Known = (Rgb, Rgb, Rgb, bool);

/// The answer `work` gives for `key`: the theme's ink and paper, a mark's
/// colour, and whether it is a highlight. Working a mark out takes up to
/// 40µs, and the page asks for every run of every mark on every frame, so
/// each answer is kept. A reader uses a few colours, so the table is
/// emptied only if it ever grows large.
fn known(key: Known, work: impl FnOnce() -> (Rgb, Rgb)) -> (Rgb, Rgb) {
    thread_local! {
        static KNOWN: std::cell::RefCell<std::collections::HashMap<Known, (Rgb, Rgb)>> =
            std::cell::RefCell::default();
    }
    if let Some(known) = KNOWN.with_borrow(|known| known.get(&key).copied()) {
        return known;
    }
    let pair = work();
    KNOWN.with_borrow_mut(|known| {
        if known.len() >= 256 {
            known.clear();
        }
        known.insert(key, pair);
    });
    pair
}

/// `ground` moved away from `ink` — towards white under dark ink, black
/// under light — until the two are `target` apart. A ground that *is* the
/// ink, a black mark under black type, goes the way there is room.
fn lift(ground: Rgb, ink: Rgb, target: f64) -> Rgb {
    let darker = if ground == ink {
        contrast_ratio(ink, WHITE) > contrast_ratio(ink, BLACK)
    } else {
        luminance(ink) < luminance(ground)
    };
    let pole = if darker { WHITE } else { BLACK };
    let mut amount = 0.0;
    while amount < 1.0 && contrast_ratio(mix(ground, pole, amount), ink) < target {
        amount += 0.02;
    }
    mix(ground, pole, amount.min(1.0))
}

/// How far apart a highlight and the paper are, at least, in OKLab: about
/// as far as the selection stands from a light theme's paper.
pub const MARK_SEEN: f64 = 0.08;

/// `ground` made more colourful, keeping its lightness and hue, until it is
/// [`MARK_SEEN`] from `paper`, or as far as the screen's colours go. A grey
/// has no hue to strengthen and is left as it is.
///
/// With `within`, it stops where the screen's colours end, since a colour
/// past them is clipped, which moves its hue: a line's colour is shown as
/// it comes out of here. A highlight's goes on to be lifted off the words,
/// and the clipping lets a pale yellow stand off a pale paper.
fn apart(ground: Rgb, paper: Rgb, within: bool) -> Rgb {
    let [l, a, b] = oklab(ground);
    if a.hypot(b) < 1e-3 {
        return ground;
    }
    let mut gain = 1.0;
    let mut out = ground;
    while gain < 8.0 && distance(out, paper) < MARK_SEEN {
        gain += 0.1;
        let wanted = [l, a * gain, b * gain];
        if within && !(linear_of(wanted).iter()).all(|c| (-1e-4..=1.0 + 1e-4).contains(c)) {
            break;
        }
        out = from_oklab(wanted);
    }
    out
}

/// How much colour a mark keeps, at least, in OKLab chroma, wherever it
/// had that much to begin with. Near black there is little room for colour,
/// and without this a yellow, an orange and a pink mark come out as one
/// brown on Amber Night.
pub const MARK_CHROMA: f64 = 0.06;

/// `ground` given the hue of `colour`, the mark as it was chosen, and at
/// least [`MARK_CHROMA`] of colour, or as much as `colour` had where that
/// is less. Its lightness stays. Where the screen has no colour that
/// strong at that lightness, it gets as much as the screen has. A grey
/// mark stays grey.
///
/// Also says whether it got all the colour it asked for.
fn hued(ground: Rgb, colour: Rgb) -> (Rgb, bool) {
    let [l, a, b] = oklab(ground);
    let [_, own_a, own_b] = oklab(colour);
    let own = own_a.hypot(own_b);
    if own < 1e-3 {
        return (ground, true);
    }
    let (cos, sin) = (own_a / own, own_b / own);
    let asked = a.hypot(b).max(MARK_CHROMA.min(own));
    let mut chroma = asked;
    loop {
        let wanted = [l, chroma * cos, chroma * sin];
        let made = from_oklab(wanted);
        let [ml, ma, mb] = oklab(made);
        let off = (ml - l).abs() + (ma - wanted[1]).abs() + (mb - wanted[2]).abs();
        if off < 0.01 || chroma <= 0.0 {
            return (made, chroma >= asked);
        }
        chroma = (chroma - 0.005).max(0.0);
    }
}

/// `ground` made lighter, where it lies under lighter words, until it has
/// room for the colour [`hued`] asks of it for `colour`, or until it is no
/// more than `target` from the words. Near black there is room for little
/// colour, and a mark on a near-black theme is otherwise as dark as the
/// paper allows. Under darker words, and wherever there is room already, it
/// stays as it is.
fn roomier(ground: Rgb, words: Rgb, target: f64, colour: Rgb) -> Rgb {
    if luminance(words) <= luminance(ground) {
        return ground;
    }
    let [l, a, b] = oklab(ground);
    let mut shown = ground;
    let mut at = l;
    while !hued(shown, colour).1 && at < 1.0 {
        at += 0.005;
        let next = from_oklab([at, a, b]);
        if contrast_ratio(next, words) < target {
            break;
        }
        shown = next;
    }
    shown
}

/// `ground` made lighter or darker, towards `ink`, until the two are no
/// more than `target` apart. Only its lightness moves, so it keeps its
/// colour.
fn lower(ground: Rgb, ink: Rgb, target: f64) -> Rgb {
    let [l, a, b] = oklab(ground);
    let step = if oklab(ink)[0] > l { 0.005 } else { -0.005 };
    let mut shown = ground;
    let mut at = l;
    loop {
        at += step;
        let next = from_oklab([at, a, b]);
        if !(0.0..=1.0).contains(&at) || contrast_ratio(next, ink) < target {
            return shown;
        }
        shown = next;
    }
}

/// The distance between two colours in OKLab.
pub fn distance(one: Rgb, two: Rgb) -> f64 {
    let ([l, a, b], [m, c, d]) = (oklab(one), oklab(two));
    ((l - m).powi(2) + (a - c).powi(2) + (b - d).powi(2)).sqrt()
}

/// How well black type reads on a highlight as it goes into the file. 4.5:1
/// is not enough: WCAG's ratio overrates black on a saturated mid-tone, and
/// a mid blue at 4.6:1 is heavy to read through. 7:1 is also what a
/// recoloured page asks of the words on a mark.
pub const MARK_READS: f64 = 7.0;

/// **A highlight's colour as it goes into the file**: light enough that black
/// type under it reads at [`MARK_READS`]. Every reader multiplies a highlight
/// into the page, pdfium included, so under a black or a dark brown mark the
/// words are gone in Preview and Acrobat too, and no recolouring can bring
/// back what the pixels no longer hold.
///
/// **Brighter first, paler only after.** The colour keeps its hue and
/// saturation and gains value — straight up the picker's square — and only a
/// colour that is still too dark at full value, a deep blue, is then washed
/// towards white. Washed from the start, a more saturated colour would be
/// lifted paler, and the picker's knob would go left as the pointer goes right.
pub fn legible(colour: Rgb) -> Rgb {
    let reads = |c: Rgb| contrast_ratio(c, BLACK) >= MARK_READS;
    if reads(colour) {
        return colour;
    }
    let top = colour.iter().copied().max().unwrap_or(0);
    if top == 0 {
        return lift(colour, BLACK, MARK_READS);
    }
    let scaled = |by: f64| colour.map(|c| (f64::from(c) * by).round().min(255.0) as u8);
    let most = 255.0 / f64::from(top);
    if !reads(scaled(most)) {
        return lift(scaled(most), BLACK, MARK_READS);
    }
    // The least brightening that reads: luminance only rises with it.
    let (mut low, mut high) = (1.0, most);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if reads(scaled(middle)) {
            high = middle;
        } else {
            low = middle;
        }
    }
    scaled(high)
}

/// One of the six colours as the swatches offer it: [`legible`], or the text
/// unchanged where it is no colour at all.
pub fn offered(text: &str) -> String {
    read_colour(text).map_or_else(|| text.to_string(), |rgb| hex(legible(rgb)))
}

/// How far an accent has to stand from the surround to be a shape on it.
/// Solarized Light's blue, at 2.9:1, is plainly a button there; Professional's
/// navy, at 1.06:1, is a label with nothing around it.
const ACCENT_ON_SURROUND: f64 = 1.5;

pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    let (one, two) = (luminance(a), luminance(b));
    let (high, low) = if one >= two { (one, two) } else { (two, one) };
    (high + 0.05) / (low + 0.05)
}

/// A colour as CSS writes it, which is how it reaches both the stylesheet and
/// an icon. An inline `<svg>` is parsed by usvg with no cascade behind it, so
/// a shade it is to be drawn in has to arrive as a string — see `Icon` in
/// `app.rs`.
pub fn hex(colour: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", colour[0], colour[1], colour[2])
}

/// `colour` made `deeper` darker in OKLab lightness and `richer` more
/// chromatic, keeping its hue. A grey has no hue to keep and only darkens.
fn toasted(colour: Rgb, deeper: f64, richer: f64) -> Rgb {
    let [l, a, b] = oklab(colour);
    let chroma = a.hypot(b);
    let gain = if chroma < 1e-4 {
        0.0
    } else {
        (chroma + richer) / chroma
    };
    from_oklab([l - deeper, a * gain, b * gain])
}

fn oklab(colour: Rgb) -> [f64; 3] {
    let lin = |value: u8| {
        let c = value as f64 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b] = colour.map(lin);
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

fn from_oklab(lab: [f64; 3]) -> Rgb {
    let [red, green, blue] = linear_of(lab);
    let gamma = |c: f64| {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.0031308 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    };
    [gamma(red), gamma(green), gamma(blue)]
}

/// An OKLab colour in linear sRGB, which is on the screen where every
/// channel lies between 0 and 1.
fn linear_of([l, a, b]: [f64; 3]) -> [f64; 3] {
    let l_ = (l + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m_ = (l - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s_ = (l - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
        -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
        -0.0041960771 * l_ - 0.7034186147 * m_ + 1.7076127010 * s_,
    ]
}

/// `amount` of `b` in `a`.
pub fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    let mut out = [0u8; 3];
    for channel in 0..3 {
        out[channel] =
            (a[channel] as f64 + (b[channel] as f64 - a[channel] as f64) * amount).round() as u8;
    }
    out
}

/// Which of a theme's colours could not be read, by field name.
///
/// The app raises this as a notice, because the whole argument for keeping
/// themes as TOML is that somebody, or something asked on their behalf, will
/// write one and get the notation wrong, and a theme that silently renders
/// black on white is hard to diagnose.
pub fn unreadable(theme: &crate::theme::Theme) -> Vec<&'static str> {
    let mut bad = Vec::new();
    let mut check = |field: &'static str, value: Option<&String>| {
        if let Some(value) = value {
            if read_colour(value).is_none() {
                bad.push(field);
            }
        }
    };
    check("text", Some(&theme.text));
    check("background", Some(&theme.background));
    check("accent", theme.accent.as_ref());
    check("link", theme.link.as_ref());
    check("selection_area", theme.selection_area.as_ref());
    check("selection_text", theme.selection_text.as_ref());
    check("surround", theme.surround.as_ref());
    check("bars", theme.bars.as_ref());
    bad
}

/// A theme as it will actually be drawn.
///
/// Every absent colour is derived here and nowhere else, so the renderer, the
/// stylesheet and anything that shows a swatch are looking at the same
/// numbers. `keep_colour` is not a theme's to say — it is the `keep_colour`
/// setting — so it is passed in.
pub fn resolve(theme: &crate::theme::Theme, keep_colour: bool) -> Palette {
    let read = |value: &Option<String>| value.as_deref().and_then(read_colour);
    let text = read_colour(&theme.text).unwrap_or(FALLBACK.text);
    let background = read_colour(&theme.background).unwrap_or(FALLBACK.background);
    let accent = read(&theme.accent).unwrap_or_else(|| mix(background, text, 0.62));
    // Absent means "use the accent", as the field's comment in `theme.rs`
    // says.
    let link = read(&theme.link).unwrap_or(accent);
    // And absent selection means "derive it from the accent" — a wash of it
    // over the paper, so it reads as a highlight rather than as a block.
    let selection_area =
        read(&theme.selection_area).unwrap_or_else(|| mix(background, accent, 0.4));
    // The ink on that ground, derived from the ground: whichever of the
    // theme's two extremes stands out from it more. A lightness threshold
    // would assume dark ink, and on a dark theme give paper on a dark wash.
    let selection_text = read(&theme.selection_text).unwrap_or_else(|| {
        if contrast_ratio(text, selection_area) >= contrast_ratio(background, selection_area) {
            text
        } else {
            background
        }
    });
    let mut palette = Palette {
        text,
        background,
        accent,
        link,
        selection_area,
        selection_text,
        surround: background,
        bars: read(&theme.bars).unwrap_or(background),
        recolor: theme.recolor,
        keep_colour,
    };
    palette.surround = read(&theme.surround)
        .unwrap_or_else(|| mix(background, BLACK, if palette.dark() { 0.34 } else { 0.07 }));
    palette
}

/// The ink for words on a filled button of `fill`.
fn on_fill(fill: Rgb) -> Rgb {
    let dark = mix(fill, BLACK, 0.82);
    if contrast_ratio(fill, WHITE) >= contrast_ratio(fill, dark) {
        WHITE
    } else {
        dark
    }
}

/// Whether a theme shows a light page: its background, or white where it
/// leaves the page as printed. The Theme menu lists a built-in theme under
/// Light or Dark by this.
pub fn shows_light(theme: &crate::theme::Theme) -> bool {
    let paper = if theme.recolor {
        read_colour(&theme.background).unwrap_or(WHITE)
    } else {
        WHITE
    };
    luminance(paper) >= 0.35
}

/// Hex and nothing else, checked against the alphabet.
///
/// A parser that stops at the character it cannot read and returns what it
/// has would make `#12345g` a plausible colour from a string that is not
/// one — the worst of the three possible behaviours, because it is
/// the one nobody notices. This says `None` instead of guessing.
pub fn read_colour(text: &str) -> Option<Rgb> {
    let body = text.strip_prefix('#')?;
    if !body.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |at: usize| u8::from_str_radix(&body[at..at + 1], 16).ok();
    let pair = |at: usize| u8::from_str_radix(&body[at..at + 2], 16).ok();
    match body.len() {
        // Alpha is read and dropped.
        3 | 4 => Some([digit(0)? * 17, digit(1)? * 17, digit(2)? * 17]),
        6 | 8 => Some([pair(0)?, pair(2)?, pair(4)?]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme;

    /// A light theme's bar hover is its own paper toasted: the hue kept,
    /// colour gained. A grey stays a grey.
    #[test]
    fn a_light_hover_is_toasted() {
        assert_eq!(
            toasted([0xf8, 0xf3, 0xea], 0.045, 0.028),
            [0xf2, 0xe3, 0xc7]
        );
        assert_eq!(
            toasted([0xf4, 0xec, 0xd8], 0.045, 0.028),
            [0xed, 0xdd, 0xb4]
        );
        let grey = toasted([0xf0, 0xf0, 0xf0], 0.045, 0.028);
        assert!(grey[0] == grey[1] && grey[1] == grey[2], "{grey:?}");
    }

    #[test]
    fn hex_is_read_and_everything_else_is_refused() {
        assert_eq!(read_colour("#abc"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(read_colour("#aabbcc"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(read_colour("#aabbccdd"), Some([0xaa, 0xbb, 0xcc]));
        assert_eq!(read_colour("#abcd"), Some([0xaa, 0xbb, 0xcc]));
        // A digit outside the alphabet must not come back as a plausible
        // colour.
        assert_eq!(read_colour("#12345g"), None);
        assert_eq!(read_colour("steelblue"), None);
        assert_eq!(read_colour("rgb(30, 42, 59)"), None);
        assert_eq!(read_colour("#12345"), None);
    }

    /// Selected words the app wrote read whatever pair a theme names — here
    /// an orange on a maroon, 2:1 — and a pair that already reads is left
    /// exactly as named.
    #[test]
    fn the_interface_selection_always_reads() {
        let named = Palette {
            selection_area: [0x74, 0x40, 0x46],
            selection_text: [0xc0, 0x4a, 0x2c],
            ..FALLBACK
        };
        let (area, ink) = named.selected();
        assert!(contrast_ratio(area, ink) >= 4.5, "{area:?} under {ink:?}");
        assert_eq!(
            FALLBACK.selected(),
            (FALLBACK.selection_area, FALLBACK.selection_text)
        );
    }

    /// Every theme that ships resolves, and the two named ones say what the
    /// brief says they say: the light one leaves a page alone, the dark one
    /// does not, and neither is black or white.
    #[test]
    fn the_shipped_themes_all_resolve() {
        for (id, source) in theme::BUILT_IN {
            let parsed: theme::Theme = toml::from_str(source).expect(id);
            assert!(
                unreadable(&parsed).is_empty(),
                "{id} names a colour the renderer cannot read: {:?}",
                unreadable(&parsed),
            );
            let palette = resolve(&parsed, true);
            assert_ne!(palette.text, palette.background, "{id} is invisible");
            // A page of text, and the words on a filled button, read at 4.5:1.
            let body = contrast_ratio(palette.text, palette.background);
            assert!(body >= 4.5, "{id}'s text is {body:.2}:1 on its paper");
            let button = contrast_ratio(palette.accent_contrast(), palette.accent);
            assert!(button >= 4.5, "{id}'s button text is {button:.2}:1");
            let danger = contrast_ratio(palette.negative_contrast(), palette.negative());
            assert!(danger >= 4.5, "{id}'s red button text is {danger:.2}:1");
            // And the toolbar's words on the bar.
            let bar = palette.on_bars();
            let label = contrast_ratio(bar.muted(), palette.bars);
            assert!(label >= 4.5, "{id}'s toolbar text is {label:.2}:1");
        }
    }

    /// The start screen reads whatever surround a theme stands its pages on:
    /// written on it in the ink, or in the paper where the surround is nearer
    /// the ink — a dark surround under a light theme. Its small print at 4.5:1,
    /// or as loud as `muted` where the theme leaves no room, and its button a
    /// shape on the surround.
    #[test]
    fn the_start_screen_reads_on_any_ground() {
        for (id, source) in theme::BUILT_IN {
            let parsed: theme::Theme = toml::from_str(source).expect(id);
            let palette = resolve(&parsed, true).on_surround();
            let seen = |ink| contrast_ratio(ink, palette.surround);
            let muted = seen(palette.muted());
            for (what, ink) in [("note", palette.note()), ("faint", palette.faint())] {
                let ratio = seen(ink);
                assert!(
                    ratio >= 4.5 || ratio >= muted - 0.01,
                    "{id}: {what} {ratio:.2}:1"
                );
            }
            let button = seen(palette.accent);
            assert!(button >= ACCENT_ON_SURROUND, "{id}: button {button:.2}:1");
        }
        // And the theme this is for: dark surround, light paper, whose navy
        // the surround swallows. Every other theme keeps its own accent.
        for (id, source) in theme::BUILT_IN {
            let parsed: theme::Theme = toml::from_str(source).unwrap();
            let theme = resolve(&parsed, true);
            let on = theme.on_surround();
            let professional = *id == "professional";
            assert_eq!(on.text == theme.background, professional, "{id}");
            assert_eq!(on.accent != theme.accent, professional, "{id}");
        }
    }

    /// The quietest words can be read: 4.5:1 on the background, a menu and the
    /// start screen of every shipped theme whose own ink leaves room for it,
    /// and never louder than `muted`. And a line is a line on all of them.
    #[test]
    fn faint_words_can_be_read() {
        for (id, source) in theme::BUILT_IN {
            let parsed: theme::Theme = toml::from_str(source).expect(id);
            let palette = resolve(&parsed, true);
            let faint = palette.worst(palette.faint());
            let muted = palette.worst(palette.muted());
            assert!(faint >= 4.5 || faint >= muted - 0.01, "{id}: {faint:.2}");
            assert!(faint <= muted + 0.01, "{id}: faint is louder than muted");
            let note = palette.worst(palette.note());
            assert!(note >= 4.5 || note >= muted - 0.01, "{id}: note {note:.2}");
            let on = |ink, grounds: &[Rgb]| {
                grounds
                    .iter()
                    .map(|&under| contrast_ratio(ink, under))
                    .fold(f64::INFINITY, f64::min)
            };
            let chosen = on(
                palette.accent_ink(),
                &[palette.accent_soft(), palette.bar_accent()],
            );
            assert!(chosen >= 4.5, "{id}: the accent on its tint is {chosen:.2}");
            let red = on(palette.negative(), &[palette.surface(), palette.bar_sunk()]);
            assert!(red >= 3.0, "{id}: the red is {red:.2}");
            let line = palette.line();
            let seen = contrast_ratio(line, palette.surface())
                .min(contrast_ratio(line, palette.background));
            assert!(seen >= 1.2, "{id}: a line nobody can see, {seen:.2}");
        }
    }

    /// **Words under a highlight read as well as words on the paper**, up to
    /// 7:1 on a recoloured page and on one left as it is, in the six
    /// defaults and in dark and mid-tone marks — black, a
    /// saturated blue, a grey, a brown, as they go into the file — on every
    /// shipped theme and on a purple one of a reader's own, with a purple
    /// mark under its purple ink.
    #[test]
    fn a_highlight_keeps_its_words_readable() {
        let purple = "name = \"Purple\"\ntext = \"#7d34b5\"\nbackground = \"#d7bed7\"\n";
        let sources = theme::BUILT_IN.iter().map(|(_, source)| *source);
        for source in sources.chain([purple]) {
            let theme: theme::Theme = toml::from_str(source).expect("parses");
            for keep_colour in [false, true] {
                let palette = resolve(&theme, keep_colour);
                // A page left as it is reads as the file does.
                let target = if palette.recolor {
                    contrast_ratio(palette.background, palette.text).min(7.0)
                } else {
                    MARK_READS
                } - 0.05;
                for value in [
                    "#ffd60a", "#7bed9f", "#ff6b6b", "#74c0fc", "#ffa94d", "#da77f2", "#000000",
                    "#0a25ff", "#5961ff", "#777777", "#3c3024", "#7a7068", "#808080",
                ] {
                    let (ground, words) = palette.marked(legible(read_colour(value).unwrap()));
                    let ratio = contrast_ratio(ground, words);
                    // Where the ink reads at less than 7:1 on the paper, a
                    // mark as light as the paper cannot stand off it, and
                    // its words give up some of their contrast, down to
                    // 4.5:1, to make room. See the test below.
                    let room = contrast_ratio(palette.background, palette.text) < 7.0;
                    assert!(
                        ratio >= target || (room && ratio >= 4.45),
                        "{}: {value} at {ratio:.2}",
                        theme.name
                    );
                }
            }
        }
    }

    /// A colour made more colourful to stand off the paper keeps its hue,
    /// however near the edge of the screen's colours it starts.
    #[test]
    fn apart_keeps_the_hue() {
        let papers = [[0xf4, 0xec, 0xd8], [0xfd, 0xf6, 0xe3], [0x28, 0x2a, 0x36]];
        for paper in papers {
            for r in (0..=255).step_by(17) {
                for g in (0..=255).step_by(17) {
                    for b in (0..=255).step_by(17) {
                        let ground = [r as u8, g as u8, b as u8];
                        let hue = |c: Rgb| {
                            let [_, a, b] = oklab(c);
                            (a.hypot(b) > 0.02).then(|| b.atan2(a))
                        };
                        let moved = apart(ground, paper, true);
                        if let (Some(was), Some(now)) = (hue(ground), hue(moved)) {
                            assert!(
                                (now - was).sin().abs() < 0.1,
                                "{ground:?} turned to {moved:?} on {paper:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// **A line under or through words, or a box, keeps its colour on a
    /// recoloured page**: its hue, and its distance from the paper, on
    /// every shipped theme that recolours.
    #[test]
    fn a_line_keeps_its_colour_on_a_recoloured_page() {
        for (id, source) in theme::BUILT_IN {
            let theme: theme::Theme = toml::from_str(source).expect("parses");
            for keep_colour in [false, true] {
                let palette = resolve(&theme, keep_colour);
                if !palette.recolor {
                    continue;
                }
                // A dark blue line is as far from the paper as the
                // recolouring puts a dark blue, not lifted off the ink
                // into a pale band as a highlight is.
                let navy = read_colour("#1c3d8f").unwrap();
                let line = palette.line_on_page(navy);
                let drawn = Palette {
                    keep_colour: true,
                    ..palette
                }
                .drawn(navy);
                assert!(
                    distance(line, palette.background) >= distance(drawn, palette.background),
                    "{id}, {keep_colour}: {line:?} is nearer the paper than {drawn:?}"
                );
                assert!(
                    distance(line, palette.background)
                        > distance(palette.on_page(navy), palette.background),
                    "{id}, {keep_colour}: the line is as faint as a highlight"
                );
                // And it keeps its hue: more blue than red.
                assert!(line[2] > line[0], "{id}, {keep_colour}: {line:?}");
                // So does every other colour made more colourful to stand
                // off the paper: it is never clipped into another hue.
                for colour in ["#2e7d32", "#ef6c00", "#c2185b", "#ffd400", "#00838f"] {
                    let colour = read_colour(colour).unwrap();
                    let drawn = Palette {
                        keep_colour: true,
                        ..palette
                    }
                    .drawn(colour);
                    let line = palette.line_on_page(colour);
                    let hue = |c: Rgb| {
                        let [_, a, b] = oklab(c);
                        (a.hypot(b) > 0.02).then(|| b.atan2(a))
                    };
                    if let (Some(was), Some(now)) = (hue(drawn), hue(line)) {
                        let turned = (now - was).sin().abs();
                        assert!(
                            turned < 0.1,
                            "{id}, {keep_colour}: {drawn:?} turned to {line:?}"
                        );
                    }
                }
            }
        }
    }

    /// **A highlight can be seen on the page**, on every shipped theme that
    /// recolours, in every shipped palette, whether pictures are recoloured
    /// or not: [`MARK_SEEN`] from the paper, or else as far as words at 4.5:1
    /// leave room for. Solarized Light's paper is so light that only the
    /// second holds there. And the six colours stay six: no two of the
    /// default palette come out as one grey, or as one brown on Amber
    /// Night.
    #[test]
    fn a_highlight_stands_off_the_paper() {
        let palettes: Vec<(&str, Vec<String>)> = crate::palettes::BUILT_IN
            .iter()
            .map(|(id, source)| {
                let read: crate::palettes::HighlightPalette =
                    toml::from_str(source).expect("parses");
                (*id, read.colors)
            })
            .collect();
        for (id, source) in theme::BUILT_IN {
            let theme: theme::Theme = toml::from_str(source).expect("parses");
            for keep_colour in [false, true] {
                let palette = resolve(&theme, keep_colour);
                if !palette.recolor {
                    continue;
                }
                for (set, colours) in &palettes {
                    let shown: Vec<(Rgb, Rgb)> = colours
                        .iter()
                        .map(|value| palette.marked(legible(read_colour(value).unwrap())))
                        .collect();
                    for (value, &(ground, words)) in colours.iter().zip(&shown) {
                        let apart = distance(ground, palette.background);
                        let reads = contrast_ratio(ground, words);
                        assert!(
                            apart >= MARK_SEEN - 0.005 || reads < 4.6,
                            "{id}, {set}, {keep_colour}: {value} is {apart:.3} from the paper"
                        );
                    }
                    if *set != crate::palettes::DEFAULT {
                        continue;
                    }
                    for one in 0..shown.len() {
                        for other in 0..one {
                            let apart = distance(shown[one].0, shown[other].0);
                            assert!(
                                apart >= 0.02,
                                "{id}, {keep_colour}: {} and {} come out {apart:.3} apart",
                                colours[one],
                                colours[other]
                            );
                        }
                    }
                }
            }
        }
    }

    /// **A dark colour goes in brighter, not paler**, where brighter is
    /// enough: the same hue and saturation, more value. A blue that is too
    /// dark even at full value is then washed, and reads all the same.
    #[test]
    fn a_dark_colour_is_brightened_before_it_is_washed() {
        let saturation = |c: Rgb| {
            let (top, bottom) = (*c.iter().max().unwrap(), *c.iter().min().unwrap());
            f64::from(top - bottom) / f64::from(top.max(1))
        };
        for value in [
            "#20204f", "#3c3024", "#401010", "#404010", "#000000", "#0a25ff",
        ] {
            let given = read_colour(value).unwrap();
            let taken = legible(given);
            assert!(
                contrast_ratio(taken, BLACK) >= MARK_READS,
                "{value} went in as {taken:?}"
            );
            let top = f64::from(*given.iter().max().unwrap()).max(1.0);
            let full = given.map(|c| (f64::from(c) * 255.0 / top).round() as u8);
            if contrast_ratio(full, BLACK) >= MARK_READS {
                assert!(
                    (saturation(taken) - saturation(given)).abs() < 0.02,
                    "{value} went in as {taken:?}, paler than it was",
                );
            }
        }
    }

    /// **A mid-tone theme gets nothing it did not name.** A purple theme of
    /// a reader's own, dark by its paper and light by its surface, gets no
    /// white selected nav item and no brown Delete button.
    #[test]
    fn a_mid_tone_theme_keeps_to_its_own_colours() {
        let purple: theme::Theme = toml::from_str(
            "name = \"Purple\"\ntext = \"#7d34b5\"\nbackground = \"#ca81cb\"\naccent = \"#a549b1\"\n",
        )
        .expect("parses");
        let palette = resolve(&purple, true);
        assert_eq!(palette.accent_ink(), palette.text);
        let [r, g, b] = palette.negative();
        assert!(
            r as f64 > 2.5 * g.max(b) as f64,
            "a red, not a brown: {r} {g} {b}"
        );
    }

    /// A theme naming two colours gets the other four, and they are not the
    /// fallback's: five lines is enough because of `resolve`.
    #[test]
    fn the_colours_a_theme_leaves_out_are_derived() {
        let bare: theme::Theme =
            toml::from_str("name = \"Bare\"\ntext = \"#ffffff\"\nbackground = \"#202020\"\n")
                .expect("parses");
        let palette = resolve(&bare, true);
        assert_eq!(
            palette.link, palette.accent,
            "link falls back to the accent"
        );
        assert_ne!(palette.accent, FALLBACK.accent);
        assert_ne!(palette.selection_area, palette.background);
        // The ink on a dark theme's dark selection is its ink, not its paper.
        assert_eq!(palette.selection_text, palette.text);
    }

    /// The surround is derived unless the theme names one, and then it is that.
    #[test]
    fn a_theme_may_name_its_ground() {
        let source = "name = \"G\"\ntext = \"#ffffff\"\nbackground = \"#202020\"\n";
        let bare: theme::Theme = toml::from_str(source).expect("parses");
        assert_eq!(resolve(&bare, true).surround, mix([0x20; 3], BLACK, 0.34));
        let named: theme::Theme =
            toml::from_str(&format!("{source}surround = \"#2a1f3d\"\n")).expect("parses");
        assert_eq!(resolve(&named, true).surround, [0x2a, 0x1f, 0x3d]);
    }

    /// The bars use the background unless the theme sets a colour for them.
    /// Dark bars on a light theme get the light background colour as text.
    #[test]
    fn a_theme_may_name_its_bars() {
        let source =
            "name = \"T\"\ntext = \"#2b2f36\"\nbackground = \"#f2f3f5\"\naccent = \"#2f5b8c\"\n";
        let bare = resolve(&toml::from_str(source).expect("parses"), true);
        assert_eq!(bare.on_bars(), bare);
        let named = resolve(
            &toml::from_str(&format!("{source}bars = \"#3c3f42\"\n")).expect("parses"),
            true,
        );
        let on = named.on_bars();
        assert_eq!(on.background, [0x3c, 0x3f, 0x42]);
        assert_eq!(on.text, named.background, "light words on the dark bar");
        assert!(contrast_ratio(on.muted(), on.background) >= 4.5);
        assert!(contrast_ratio(on.accent, on.background) >= 3.0);
    }

    /// And a colour that cannot be read is named rather than guessed at.
    #[test]
    fn an_unreadable_colour_is_reported() {
        let wrong: theme::Theme = toml::from_str(
            "name = \"Wrong\"\ntext = \"steelblue\"\nbackground = \"#fff\"\naccent = \"#12345g\"\n",
        )
        .expect("parses");
        assert_eq!(unreadable(&wrong), vec!["text", "accent"]);
        // And what is drawn is the fallback's, not a plausible colour from a
        // string that is not one.
        assert_eq!(resolve(&wrong, true).text, FALLBACK.text);
    }
}
