//! A page of the text view: where each of its letters stands, on the page
//! as it is printed and in the column of text.
//!
//! Everything that is kept about a page, such as a highlight, a match or a
//! link, is a rectangle in the page's own points, and it stays one here. A
//! [`Flow`] says where in the column the letters of such a rectangle are, and
//! which place on the page a point in the column is. So the text view needs
//! no marks, no search and no selection of its own.
//!
//! The lines are broken by the app, which has the fonts. This module only
//! holds the result.

use crate::blocks::Kind;
use crate::render::{Cell, Rect};

/// A letter in the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Its character in the page's text. See [`crate::blocks::Letter::at`].
    pub at: u32,
    /// Its place across the column, in CSS pixels.
    pub left: f32,
    pub width: f32,
    /// Its box on the page as printed, in points.
    pub cell: Cell,
}

/// A line of the column.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: Kind,
    /// The band its letters stand in, in CSS pixels from the page's top. It
    /// does not include the space between the lines.
    pub top: f64,
    pub height: f64,
    /// Its letters in [`Flow::letters`], from left to right.
    pub letters: std::ops::Range<usize>,
    /// The part of the printed page its letters come from.
    pub from: Rect,
}

/// A part of the page that is shown as it is printed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Picture {
    /// Where it is on the page, in points.
    pub area: Rect,
    /// Where it is in the column, in CSS pixels.
    pub place: Rect,
    /// Whether it stands in a line of text. It is a letter of that line too.
    pub inline: bool,
    /// How far it is turned to the right, in degrees.
    pub turned: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flow {
    pub height: f64,
    pub letters: Vec<Placed>,
    pub lines: Vec<Line>,
    pub pictures: Vec<Picture>,
}

impl Flow {
    /// The same lines, `zoom` times as large.
    pub fn scaled(&self, zoom: f64) -> Flow {
        let narrow = zoom as f32;
        Flow {
            height: (self.height * zoom).round(),
            letters: (self.letters.iter())
                .map(|letter| Placed {
                    left: letter.left * narrow,
                    width: letter.width * narrow,
                    ..*letter
                })
                .collect(),
            lines: (self.lines.iter())
                .map(|line| Line {
                    top: line.top * zoom,
                    height: line.height * zoom,
                    ..line.clone()
                })
                .collect(),
            pictures: (self.pictures.iter())
                .map(|picture| Picture {
                    place: Rect {
                        left: picture.place.left * zoom,
                        top: picture.place.top * zoom,
                        width: picture.place.width * zoom,
                        height: picture.place.height * zoom,
                    },
                    ..*picture
                })
                .collect(),
        }
    }

    /// Where the letters inside `rect`, a rectangle in the page's points, are
    /// in the column: one rectangle for each stretch of a line.
    pub fn words(&self, rect: Rect) -> Vec<Rect> {
        let inside = |cell: &Cell| {
            let (x, y) = (
                f64::from(cell.left + cell.width / 2.0),
                f64::from(cell.top + cell.height / 2.0),
            );
            (rect.left..=rect.left + rect.width).contains(&x)
                && (rect.top..=rect.top + rect.height).contains(&y)
        };
        let mut out = Vec::new();
        for line in self.lines.iter().filter(|line| meets(line.from, rect)) {
            let mut open: Option<(f32, f32)> = None;
            let mut close = |open: &mut Option<(f32, f32)>| {
                if let Some((left, right)) = open.take() {
                    out.push(Rect {
                        left: f64::from(left),
                        top: line.top,
                        width: f64::from(right - left),
                        height: line.height,
                    });
                }
            };
            for letter in &self.letters[line.letters.clone()] {
                if inside(&letter.cell) {
                    let right = letter.left + letter.width;
                    open = Some(open.map_or((letter.left, right), |(from, to)| {
                        (from.min(letter.left), to.max(right))
                    }));
                } else {
                    close(&mut open);
                }
            }
            close(&mut open);
        }
        out
    }

    /// Where the letters and the pictures inside `rect` are, from the top.
    /// None, if the text view does not show what is there, such as a running
    /// head.
    pub fn places(&self, rect: Rect) -> Vec<Rect> {
        let mut out = self.words(rect);
        for picture in self.pictures.iter().filter(|picture| !picture.inline) {
            let area = picture.area;
            let (left, top) = (area.left.max(rect.left), area.top.max(rect.top));
            let right = (area.left + area.width).min(rect.left + rect.width);
            let bottom = (area.top + area.height).min(rect.top + rect.height);
            // A line above a figure may reach into its edge.
            if right > left && bottom - top >= 0.5 * area.height.min(rect.height) {
                let part = Rect {
                    left,
                    top,
                    width: right - left,
                    height: bottom - top,
                };
                out.push(picture.place_of(part));
            }
        }
        out.sort_by(|a, b| a.top.total_cmp(&b.top));
        out
    }

    /// The line of letters nearest to `y`, or the picture if one is nearer.
    fn nearest(&self, y: f64) -> Option<Result<&Line, &Picture>> {
        let away = |top: f64, height: f64| (top - y).max(y - top - height).max(0.0);
        let line = (self.lines.iter())
            .filter(|line| !line.letters.is_empty())
            .map(|line| (away(line.top, line.height), line))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let picture = (self.pictures.iter())
            .filter(|picture| !picture.inline)
            .map(|picture| (away(picture.place.top, picture.place.height), picture))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((far, picture)) = picture {
            if line.as_ref().is_none_or(|(near, _)| far < *near) {
                return Some(Err(picture));
            }
        }
        line.map(|(_, line)| Ok(line))
    }

    /// The characters of the line at `y`, or none if a picture is there.
    pub fn line_at(&self, y: f64) -> Option<impl Iterator<Item = u32> + '_> {
        let line = self.nearest(y)?.ok()?;
        Some((self.letters[line.letters.clone()].iter()).map(|letter| letter.at))
    }

    /// The place on the printed page, in points, of a point in the column:
    /// the same side of the nearest letter, or the same place in a picture.
    pub fn unplace(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let line = match self.nearest(y)? {
            Ok(line) => line,
            Err(picture) => return Some(picture.point(x, y)),
        };
        let aside = |letter: &Placed| {
            let (left, right) = (
                f64::from(letter.left),
                f64::from(letter.left + letter.width),
            );
            (left - x).max(x - right).max(0.0)
        };
        let letter = (self.letters[line.letters.clone()].iter())
            .min_by(|a, b| aside(a).total_cmp(&aside(b)))?;
        // Well inside its box, where no other letter's box reaches.
        let along =
            ((x - f64::from(letter.left)) / f64::from(letter.width.max(0.1))).clamp(0.05, 0.95);
        let cell: Rect = letter.cell.into();
        Some((cell.left + along * cell.width, cell.top + cell.height / 2.0))
    }

    /// How far down the column a place `down` the printed page is, both in
    /// their own units: the heading that begins there or a little under it,
    /// or else the first line or picture that does. A link says how far down
    /// the page it leads and not to which of its columns.
    pub fn down(&self, down: f64) -> f64 {
        let lines = (self.lines.iter()).map(|line| {
            (
                line.from.top,
                line.top,
                matches!(line.kind, Kind::Heading(_)),
            )
        });
        let pictures = (self.pictures.iter().filter(|picture| !picture.inline))
            .map(|picture| (picture.area.top, picture.place.top, false));
        lines
            .chain(pictures)
            .map(|(printed, top, heading)| {
                let off = printed - down;
                // A place is given as the top of the line it leads to, or up
                // to a few lines over it.
                let far = if (-3.0..40.0).contains(&off) {
                    if heading {
                        0.0
                    } else {
                        1.0 + off.max(0.0)
                    }
                } else {
                    100.0 + off.abs()
                };
                (far, top)
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(0.0, |(_, top)| top)
    }

    /// How far down the column character `at` of the page is. A character
    /// that is not shown, such as one in a picture, is where the one shown
    /// before it on the page is.
    pub fn down_to(&self, at: usize) -> f64 {
        (self.lines.iter())
            .flat_map(|line| {
                self.letters[line.letters.clone()]
                    .iter()
                    .map(move |l| (l, line))
            })
            .filter(|(letter, _)| letter.at as usize <= at)
            .max_by_key(|(letter, line)| (letter.at, std::cmp::Reverse(line.top as i64)))
            .map_or(0.0, |(_, line)| line.top)
    }

    /// Where character `at` of the page is in the column, if it is shown.
    pub fn place_of(&self, at: usize) -> Option<Rect> {
        self.lines.iter().find_map(|line| {
            let letter = (self.letters[line.letters.clone()].iter())
                .find(|letter| letter.at as usize == at)?;
            Some(Rect {
                left: f64::from(letter.left),
                top: line.top,
                width: f64::from(letter.width),
                height: line.height,
            })
        })
    }

    /// Its lines of letters, from the top: the first character of each, and
    /// the box around its letters.
    pub fn text_lines(&self) -> impl Iterator<Item = (usize, Rect)> + '_ {
        self.lines.iter().filter_map(|line| {
            let letters = &self.letters[line.letters.clone()];
            let from = letters.iter().map(|letter| letter.at).min()?;
            let left = letters.iter().map(|l| l.left).reduce(f32::min)?;
            let right = (letters.iter().map(|l| l.left + l.width)).reduce(f32::max)?;
            let around = Rect {
                left: f64::from(left),
                top: line.top,
                width: f64::from(right - left),
                height: line.height,
            };
            Some((from as usize, around))
        })
    }

    /// The line that character `at` of the page is on, as
    /// [`Flow::text_lines`] has it, if the character is shown.
    pub fn line_of(&self, at: usize) -> Option<(usize, Rect)> {
        let top = self.place_of(at)?.top;
        self.text_lines().find(|(_, line)| line.top == top)
    }

    /// The middle of its last line of letters. Nought if it has none.
    pub fn foot(&self) -> f64 {
        let last = self.lines.iter().rfind(|line| !line.letters.is_empty());
        last.map_or(0.0, |line| line.top + line.height / 2.0)
    }

    /// The first character of the first line that is not above `y`, or of the
    /// last line if all of them are.
    pub fn first_at(&self, y: f64) -> Option<usize> {
        let line = (self.lines.iter())
            .filter(|line| !line.letters.is_empty())
            .find(|line| line.top + line.height / 2.0 >= y)
            .or_else(|| self.lines.iter().rfind(|line| !line.letters.is_empty()))?;
        (self.letters[line.letters.clone()].iter())
            .map(|letter| letter.at as usize)
            .min()
    }
}

impl Picture {
    /// CSS pixels to a point.
    pub fn scale(&self) -> f64 {
        let across = match self.turned % 180 {
            0 => self.area.width,
            _ => self.area.height,
        };
        self.place.width / across.max(0.1)
    }

    /// Where `part` of the page, which is inside of the picture, is in the
    /// column.
    fn place_of(&self, part: Rect) -> Rect {
        let (area, scale) = (self.area, self.scale());
        let left = part.left - area.left;
        let top = part.top - area.top;
        let right = area.left + area.width - part.left - part.width;
        let bottom = area.top + area.height - part.top - part.height;
        let (left, top, width, height) = match self.turned {
            90 => (bottom, left, part.height, part.width),
            180 => (right, bottom, part.width, part.height),
            270 => (top, right, part.height, part.width),
            _ => (left, top, part.width, part.height),
        };
        Rect {
            left: self.place.left + left * scale,
            top: self.place.top + top * scale,
            width: width * scale,
            height: height * scale,
        }
    }

    /// The place on the page of a point in the column, which is moved into
    /// the picture if it is beside it.
    pub fn point(&self, x: f64, y: f64) -> (f64, f64) {
        let Rect { width, height, .. } = self.area;
        let scale = self.scale().max(0.01);
        let (across, down) = ((x - self.place.left) / scale, (y - self.place.top) / scale);
        let (left, top) = match self.turned {
            90 => (down, height - across),
            180 => (width - across, height - down),
            270 => (width - down, across),
            _ => (across, down),
        };
        (
            self.area.left + left.clamp(0.0, width),
            self.area.top + top.clamp(0.0, height),
        )
    }
}

fn meets(a: Rect, b: Rect) -> bool {
    a.left <= b.left + b.width
        && b.left <= a.left + a.width
        && a.top <= b.top + b.height
        && b.top <= a.top + a.height
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// "abcd" and "efgh", printed as two lines of four letters ten points
    /// wide, set as lines of three letters twenty pixels wide with a picture
    /// under them.
    pub(crate) fn small() -> Flow {
        let cell = |at: usize| Cell {
            left: 100.0 + 10.0 * (at % 4) as f32,
            top: 200.0 + 12.0 * (at / 4) as f32,
            width: 10.0,
            height: 10.0,
        };
        let letters: Vec<Placed> = (0..8)
            .map(|at| Placed {
                at: at as u32,
                left: 20.0 * (at % 3) as f32,
                width: 20.0,
                cell: cell(at),
            })
            .collect();
        let line = |nth: usize, letters: std::ops::Range<usize>| Line {
            kind: Kind::Text,
            top: 30.0 * nth as f64,
            height: 24.0,
            from: Rect {
                left: 100.0,
                top: 200.0,
                width: 40.0,
                height: 22.0,
            },
            letters,
        };
        Flow {
            height: 200.0,
            lines: vec![line(0, 0..3), line(1, 3..6), line(2, 6..8)],
            letters,
            pictures: vec![Picture {
                area: Rect {
                    left: 100.0,
                    top: 300.0,
                    width: 50.0,
                    height: 40.0,
                },
                place: Rect {
                    left: 10.0,
                    top: 100.0,
                    width: 100.0,
                    height: 80.0,
                },
                inline: false,
                turned: 0,
            }],
        }
    }

    #[test]
    fn a_printed_line_is_on_every_line_its_letters_went_to() {
        let flow = small();
        let first = Rect {
            left: 100.0,
            top: 200.0,
            width: 40.0,
            height: 10.0,
        };
        let places = flow.places(first);
        assert_eq!(places.len(), 2, "{places:?}");
        assert_eq!((places[0].left, places[0].width), (0.0, 60.0));
        assert_eq!((places[1].top, places[1].width), (30.0, 20.0));
        // Half of the picture is half of it in the column.
        let half = flow.places(Rect {
            left: 125.0,
            top: 300.0,
            width: 25.0,
            height: 40.0,
        });
        assert_eq!(half.len(), 1);
        assert_eq!((half[0].left, half[0].width), (60.0, 50.0));
        // A running head is nowhere.
        assert!(flow
            .places(Rect {
                left: 100.0,
                top: 20.0,
                width: 200.0,
                height: 10.0
            })
            .is_empty());
    }

    /// A turned picture stands on its side in the column, and a place in it is
    /// still the place on the page.
    #[test]
    fn a_place_in_a_turned_picture_is_on_the_page() {
        let mut picture = small().pictures[0];
        // Its top left corner on the page is that corner of the column.
        for (turned, corner) in [
            (90, (90.0, 100.0)),
            (180, (110.0, 180.0)),
            (270, (10.0, 200.0)),
        ] {
            picture.turned = turned;
            if turned % 180 == 90 {
                (picture.place.width, picture.place.height) = (80.0, 100.0);
            } else {
                (picture.place.width, picture.place.height) = (100.0, 80.0);
            }
            assert_eq!(picture.scale(), 2.0);
            assert_eq!(picture.point(corner.0, corner.1), (100.0, 300.0));
            let part = Rect {
                left: 110.0,
                top: 325.0,
                width: 20.0,
                height: 10.0,
            };
            let place = picture.place_of(part);
            let middle = picture.point(
                place.left + place.width / 2.0,
                place.top + place.height / 2.0,
            );
            assert_eq!(middle, (120.0, 330.0), "{turned}");
            assert_eq!(place.width > place.height, turned == 180);
        }
    }

    #[test]
    fn a_point_in_the_column_is_on_its_letter_on_the_page() {
        let flow = small();
        // The right half of "e", the second letter of the second line.
        let (x, y) = flow.unplace(35.0, 40.0).unwrap();
        assert!((105.0..110.0).contains(&x), "{x}");
        assert_eq!(y, 217.0);
        // Past the end of a line is the end of its last letter.
        let (x, _) = flow.unplace(500.0, 5.0).unwrap();
        assert!((125.0..130.0).contains(&x), "{x}");
        assert_eq!(flow.unplace(60.0, 140.0), Some((125.0, 320.0)));
    }

    #[test]
    fn a_character_is_found_and_so_is_the_line_at_a_place() {
        let flow = small();
        assert_eq!(flow.down_to(4), 30.0);
        assert_eq!(flow.first_at(30.0), Some(3));
        let (from, line) = flow.line_of(4).unwrap();
        assert_eq!((from, line.top, line.width), (3, 30.0, 60.0));
        assert_eq!(flow.line_of(8), None);
        assert_eq!(flow.first_at(500.0), Some(6));
        assert!((30.0..500.0).contains(&flow.foot()));
        assert_eq!(flow.down(298.0), 100.0);
    }
}
