//! A page of the text view, painted: the letters as [`crate::typeset`] set
//! them, over the selection and the marks, and the page's pictures cut out of
//! a drawing of the page.
//!
//! A selection, a mark or a link comes here as it comes to a page, as
//! rectangles in fractions of the box ([`Ramped`]), so the rest of the reader
//! does not have to know which of the two is on screen.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use anyrender::{Glyph, PaintScene, RenderContext, Scene};
use blitz_dom::node::ComputedStyles;
use blitz_dom::Widget;
use blitz_traits::shell::ShellProvider;
use peniko::kurbo::{Affine, Rect, Vec2};
use peniko::{Color, Fill};

use crate::flow::{Flow, Picture};
use crate::layout::{Crop, Size, View};
use crate::page::{Chosen, Cut, PageWidget, Ramped};
use crate::palette::{mix, Palette};
use crate::recolor::Rgb;
use crate::typeset::Leaf;

/// What the page's component has the widget draw.
#[derive(Default)]
pub struct Shown {
    /// The page as it was last set.
    pub leaf: Option<Rc<Leaf>>,
    /// The size of the printed page, in points.
    pub paper: Size,
}

pub struct LeafWidget {
    index: usize,
    shown: Rc<RefCell<Shown>>,
    chosen: Chosen,
    /// Draws the part of the page that has its pictures on it.
    pictures: PageWidget,
    view: Rc<Cell<View>>,
}

impl LeafWidget {
    pub fn new(
        index: usize,
        shown: Rc<RefCell<Shown>>,
        chosen: Chosen,
        shell: Option<Arc<dyn ShellProvider>>,
    ) -> Self {
        let view = Rc::new(Cell::new(View::WHOLE));
        LeafWidget {
            index,
            shown,
            pictures: PageWidget::new(index, Rc::clone(&view), chosen.clone(), shell),
            chosen,
            view,
        }
    }

    /// The pictures of the page, all out of one drawing of the part of it
    /// they are on.
    fn paint_pictures(
        &mut self,
        ctx: &mut dyn RenderContext,
        flow: &Flow,
        ramped: &Ramped,
        (width, height): (f64, f64),
        density: f64,
    ) -> Scene {
        let held = flow.pictures.iter().map(|picture| picture.area);
        let Some(all) = held.map(corners).reduce(|a, b| a.union(b)) else {
            return Scene::new();
        };
        // At the size of the picture that is shown largest.
        let scale = (flow.pictures.iter())
            .map(Picture::scale)
            .fold(0.0, f64::max);
        let paper = self.shown.borrow().paper;
        self.view.set(View {
            rotation: 0,
            crop: Some(Crop {
                x: all.x0 / paper.width,
                y: all.y0 / paper.height,
                width: all.width() / paper.width,
                height: all.height() / paper.height,
            }),
        });
        let within = |area: Rect| {
            Rect::new(
                (area.x0 - all.x0) / all.width(),
                (area.y0 - all.y0) / all.height(),
                (area.x1 - all.x0) / all.width(),
                (area.y1 - all.y0) / all.height(),
            )
        };
        // What is painted in the column over a picture, as fractions of the
        // drawing.
        let into = |area: [f32; 4]| -> Vec<[f32; 4]> {
            let [left, top, right, bottom] = area.map(f64::from);
            let area = Rect::new(left * width, top * height, right * width, bottom * height);
            let on = |picture: &Picture| {
                let place = corners(picture.place);
                let shared = place.intersect(area);
                (shared.width() > 0.5 && shared.height() > 0.5).then(|| {
                    let (x0, y0) = picture.point(shared.x0, shared.y0);
                    let (x1, y1) = picture.point(shared.x1, shared.y1);
                    let part = within(Rect::new(x0, y0, x1, y1).abs());
                    [part.x0, part.y0, part.x1, part.y1].map(|side| side as f32)
                })
            };
            flow.pictures.iter().filter_map(on).collect()
        };
        self.pictures.paint_into(Ramped {
            links: ramped.links.iter().flat_map(|&area| into(area)).collect(),
            selection: ramped.selection.iter().flat_map(|&a| into(a)).collect(),
            marking: (ramped.marking.iter())
                .flat_map(|&(area, from, to)| into(area).into_iter().map(move |a| (a, from, to)))
                .collect(),
            band: None,
            shown: [0.0, 0.0, 1.0, 1.0],
        });
        let cuts: Vec<Cut> = (flow.pictures.iter())
            .map(|picture| Cut {
                from: within(corners(picture.area)),
                to: corners(picture.place).scale_from_origin(density),
                turned: picture.turned,
            })
            .collect();
        let drawn = |side: f64| (side * scale * density).round().max(1.0) as u32;
        self.pictures
            .paint_page(ctx, drawn(all.width()), drawn(all.height()), Some(&cuts))
    }
}

/// The colours that lie under the letters, from the bottom up, and the colour
/// of the letters on each.
fn grounds(theme: &Palette, ramped: &Ramped) -> Vec<([f32; 4], Rgb, Option<Rgb>)> {
    let band = ramped
        .band
        .map(|area| (area, mix(theme.background, theme.selection_area, 0.5), None));
    let marks = ramped.marking.iter().map(|&(area, _, to)| match to {
        Some(mark) if mark.highlight => {
            let (ground, ink) = theme.marked(mark.colour);
            (area, ground, Some(ink))
        }
        Some(mark) => (area, theme.line_on_page(mark.colour), None),
        // On its way out of the file.
        None => (area, theme.background, Some(theme.text)),
    });
    let selected = (ramped.selection.iter())
        .map(|&area| (area, theme.selection_area, Some(theme.selection_text)));
    band.into_iter().chain(marks).chain(selected).collect()
}

fn corners(rect: crate::render::Rect) -> Rect {
    Rect::new(
        rect.left,
        rect.top,
        rect.left + rect.width,
        rect.top + rect.height,
    )
}

fn color([r, g, b]: Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

impl Widget for LeafWidget {
    fn can_create_surfaces(&mut self, ctx: &mut dyn RenderContext) {
        self.pictures.can_create_surfaces(ctx);
    }

    fn destroy_surfaces(&mut self) {
        self.pictures.destroy_surfaces();
    }

    fn requires_redraw(&self) -> bool {
        self.pictures.requires_redraw()
    }

    fn paint(
        &mut self,
        ctx: &mut dyn RenderContext,
        _styles: &ComputedStyles,
        width: u32,
        height: u32,
        density: f64,
    ) -> Scene {
        let Some(leaf) = self.shown.borrow().leaf.clone() else {
            return Scene::new();
        };
        let theme = self.chosen.get().as_text();
        let ramped = self.chosen.ramped(self.index);
        let size = (f64::from(width) / density, f64::from(height) / density);
        let flow = Arc::clone(&leaf.flow);
        let pictures = self.paint_pictures(ctx, &flow, &ramped, size, density);
        let mut scene = Scene::new();
        self.chosen.land(self.index, false);
        self.chosen.land(self.index, true);

        let box_of = |area: [f32; 4]| {
            let [left, top, right, bottom] = area.map(f64::from);
            Rect::new(left * size.0, top * size.1, right * size.0, bottom * size.1)
        };
        let grounds: Vec<(Rect, Rgb, Option<Rgb>)> = (grounds(&theme, &ramped).into_iter())
            .map(|(area, ground, ink)| (box_of(area), ground, ink))
            .collect();
        let links: Vec<Rect> = ramped.links.iter().map(|&area| box_of(area)).collect();
        for (area, ground, _) in &grounds {
            scene.fill(
                Fill::NonZero,
                Affine::scale(density),
                color(*ground),
                None,
                area,
            );
        }
        // Over them, since what lies on a picture is painted into it.
        scene.append_scene(pictures, Affine::IDENTITY);

        // Every letter drawn costs time in every frame, so only the lines in
        // the window are.
        let [_, top, _, bottom] = ramped.shown.map(|side| f64::from(side) * size.1);
        for set in &leaf.glyphs {
            let baseline = f64::from(set.baseline);
            let tall = 1.5 * f64::from(set.size);
            if baseline + tall < top || baseline - tall > bottom {
                continue;
            }
            let middle = baseline - 0.3 * f64::from(set.size);
            let across_here = |area: &&Rect| area.y0 <= middle && middle <= area.y1;
            let links: Vec<&Rect> = links.iter().filter(across_here).collect();
            let inks: Vec<(&Rect, Rgb)> = (grounds.iter())
                .filter_map(|(area, _, ink)| Some((area, (*ink)?)))
                .filter(|(area, _)| across_here(area))
                .collect();
            let ink_of = |letter: u32| {
                let letter = &flow.letters[letter as usize];
                let x = f64::from(letter.left + letter.width / 2.0);
                let on = |area: &Rect| (area.x0..=area.x1).contains(&x);
                let link = links.iter().any(|area| on(area)).then_some(theme.link);
                let ground = inks.iter().rev().find(|(area, _)| on(area));
                ground.map(|(_, ink)| *ink).or(link).unwrap_or(theme.text)
            };
            let size = f64::from(set.size) * density;
            let embolden = match set.embolden {
                true => Vec2::new(0.02 * size, 0.015 * size),
                false => Vec2::ZERO,
            };
            // A font with no italic is slanted to the right. Down is positive
            // here, so the top of a letter has to move the other way.
            let lean =
                (set.skew).map(|angle| Affine::skew(-f64::from(angle).to_radians().tan(), 0.0));
            // On a whole pixel, as Blitz sets the interface's lines.
            let base = (baseline * density).round() as f32;
            let mut rest = set.glyphs.as_slice();
            while let Some(first) = rest.first() {
                let ink = ink_of(first.letter);
                let run = (rest.iter())
                    .position(|glyph| ink_of(glyph.letter) != ink)
                    .unwrap_or(rest.len());
                let (now, later) = rest.split_at(run);
                scene.draw_glyphs(
                    &set.font,
                    size as f32,
                    true,
                    &set.coords,
                    embolden,
                    Fill::NonZero,
                    color(ink),
                    1.0,
                    Affine::IDENTITY,
                    lean,
                    now.iter().map(|glyph| Glyph {
                        id: glyph.id,
                        x: glyph.x * density as f32,
                        y: base + glyph.y * density as f32,
                    }),
                );
                rest = later;
            }
        }
        scene
    }
}
