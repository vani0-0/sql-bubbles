//! The canvas: bubbles you drag, and wires you pull from the round port on a bubble's right.
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Key, Painter, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2, epaint::CubicBezierShape, pos2, vec2,
};

use crate::{
    app::{Adder, App, INK, MUTED, named},
    catalogue::{self, CATEGORIES, Style},
    sql::{Id, Node},
};

pub const BUBBLE_H: f32 = 34.0;
const FONT: f32 = 15.0;
const PORT: f32 = 7.0;
/// Dragging a connected bubble further than this disconnects it.
const PULL_OFF: f32 = 240.0;

#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Drag {
    #[default]
    None,
    Pan,
    Bubble { id: Id, from: Pos2 },
    Wire { from: Id },
}

#[derive(Clone, Copy)]
pub struct View {
    pub offset: Vec2,
    pub zoom: f32,
}
impl Default for View {
    fn default() -> Self {
        Self { offset: vec2(40.0, 40.0), zoom: 1.0 }
    }
}
impl View {
    pub fn to_screen(self, area: Rect, p: Pos2) -> Pos2 {
        area.min + self.offset + p.to_vec2() * self.zoom
    }
    pub fn to_world(self, area: Rect, p: Pos2) -> Pos2 {
        ((p - area.min - self.offset) / self.zoom).to_pos2()
    }
    /// Wheel zooms around the pointer; returns true when the view moved.
    pub fn handle_wheel(&mut self, ui: &Ui, area: Rect, min: f32) {
        let Some(p) = ui.input(|i| i.pointer.hover_pos()) else { return };
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let factor = pinch * (scroll * 0.0025).exp();
        if factor != 1.0 {
            let w = self.to_world(area, p);
            self.zoom = (self.zoom * factor).clamp(min, 2.5);
            self.offset = p - area.min - w.to_vec2() * self.zoom;
        }
    }
    pub fn fit(&mut self, area: Rect, bounds: Rect, max: f32, min: f32) {
        if !bounds.is_finite() || bounds.width() <= 0.0 || area.width() < 50.0 {
            return;
        }
        let b = bounds.expand(36.0);
        self.zoom = (area.width() / b.width()).min(area.height() / b.height()).clamp(min, max);
        self.offset = area.size() / 2.0 - b.center().to_vec2() * self.zoom;
    }
}

pub fn color(cat: usize) -> Color32 {
    let (r, g, b) = CATEGORIES[cat].rgb;
    Color32::from_rgb(r, g, b)
}

fn luminance(c: Color32) -> f32 {
    let f = |v: u8| (v as f32 / 255.0).powf(2.2);
    0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
}

/// Dark or white text, whichever contrasts more with the fill.
pub fn text_on(fill: Color32) -> Color32 {
    let l = luminance(fill);
    if (l + 0.05) / 0.06 > 1.05 / (l + 0.05) { Color32::from_rgb(0x14, 0x1B, 0x26) } else { Color32::WHITE }
}

pub fn darken(c: Color32, k: f32) -> Color32 {
    Color32::from_rgb((c.r() as f32 * k) as u8, (c.g() as f32 * k) as u8, (c.b() as f32 * k) as u8)
}

pub fn fill_of(n: &Node) -> Color32 {
    if n.style == Style::Start { Color32::from_rgb(0xFF, 0xBF, 0x00) } else { color(n.cat) }
}

pub fn label(n: &Node) -> String {
    let base = match n.style {
        Style::Start => "START".into(),
        Style::Query if n.word == "#STATEMENT" => "Statement".into(),
        Style::Query => "Subquery".into(),
        Style::Named => format!("{} AS ( … )", if n.word.is_empty() { "name" } else { &n.word }),
        Style::Text if n.word.trim().is_empty() => "type a value".into(),
        _ => n.word.clone(),
    };
    let base = if base.chars().count() > 42 { base.chars().take(40).collect::<String>() + "…" } else { base };
    if n.alias.trim().is_empty() { base } else { format!("{base}  AS {}", n.alias.trim()) }
}

pub fn text_width(ctx: &egui::Context, s: &str, size: f32) -> f32 {
    ctx.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), FontId::proportional(size), INK).size().x)
}

/// Font sizes snap to quarter pixels so zooming does not fill the glyph atlas.
pub fn snapped(size: f32) -> FontId {
    FontId::proportional((size * 4.0).round() / 4.0)
}

pub fn width(ctx: &egui::Context, n: &Node) -> f32 {
    let extra = match n.style {
        Style::Start => 58.0,
        _ if is_test(n) => 40.0,
        _ => 30.0,
    };
    (text_width(ctx, &label(n), FONT) + extra).max(44.0)
}

/// True-or-false bubbles are pointed, like Scratch's boolean blocks.
fn is_test(n: &Node) -> bool {
    catalogue::find(&n.word).is_some_and(|i| {
        let it = &catalogue::items()[i];
        n.style != Style::Text && it.cat == 2 && matches!(it.group.as_str(), "Combine" | "Compare" | "Match" | "Empty values")
    })
}

pub fn paint_bubble(p: &Painter, r: Rect, fill: Color32, text: &str, font: f32, pointed: bool, outline: Option<Stroke>) {
    let edge = Stroke::new(1.0, darken(fill, 0.78));
    if pointed {
        let k = (r.height() * 0.42).min(r.width() / 2.0);
        let pts = vec![pos2(r.left(), r.center().y), pos2(r.left() + k, r.top()), pos2(r.right() - k, r.top()), pos2(r.right(), r.center().y), pos2(r.right() - k, r.bottom()), pos2(r.left() + k, r.bottom())];
        if let Some(o) = outline {
            p.add(Shape::closed_line(pts.clone(), Stroke::new(o.width * 2.0 + 1.0, o.color)));
        }
        p.add(Shape::convex_polygon(pts, fill, edge));
    } else {
        let rad = r.height() / 2.0;
        if let Some(o) = outline {
            p.rect_stroke(r, rad, o, StrokeKind::Outside);
        }
        p.rect(r, rad, fill, edge, StrokeKind::Inside);
    }
    if font >= 4.0 {
        p.text(r.center(), Align2::CENTER_CENTER, text, snapped(font), text_on(fill));
    }
}

pub fn wire(p: &Painter, a: Pos2, b: Pos2, stroke: Stroke) {
    wire_to(p, a, b, stroke, false);
}

pub fn wire_to(p: &Painter, a: Pos2, b: Pos2, stroke: Stroke, mirrored: bool) {
    let k = ((b.x - a.x).abs() * 0.5).clamp(12.0, 90.0);
    // On the left half of the map wires run right to left.
    let k = if mirrored { -k } else { k };
    p.add(CubicBezierShape::from_points_stroke([a, a + vec2(k, 0.0), b - vec2(k, 0.0), b], false, Color32::TRANSPARENT, stroke));
}

impl App {
    fn world_rect(&self, ctx: &egui::Context, id: Id) -> Rect {
        let n = &self.graph.nodes[&id];
        Rect::from_min_size(pos2(n.x, n.y - BUBBLE_H / 2.0), vec2(width(ctx, n), BUBBLE_H))
    }

    fn tree_bounds(&self, ctx: &egui::Context, root: Id) -> Rect {
        self.graph.subtree(root).into_iter().fold(Rect::NOTHING, |r, i| r.union(self.world_rect(ctx, i)))
    }

    /// Lines the tree up and moves other trees down when they would overlap.
    pub fn tidy(&mut self, ctx: &egui::Context, id: Id) {
        if !self.graph.nodes.contains_key(&id) {
            return;
        }
        let root = self.graph.root(id);
        self.graph.tidy(root, &|n| width(ctx, n));
        let mut roots: Vec<(Id, Rect)> = self.graph.nodes.iter().filter(|(_, n)| n.parent.is_none()).map(|(i, _)| *i).map(|i| (i, self.tree_bounds(ctx, i))).collect();
        roots.sort_by(|a, b| a.1.top().total_cmp(&b.1.top()));
        for i in 1..roots.len() {
            let mut shift: f32 = 0.0;
            for j in 0..i {
                let r = roots[i].1.translate(vec2(0.0, shift));
                if r.expand(8.0).intersects(roots[j].1) {
                    shift += roots[j].1.bottom() + 26.0 - r.top();
                }
            }
            if shift > 0.0 {
                roots[i].1 = roots[i].1.translate(vec2(0.0, shift));
                for k in self.graph.subtree(roots[i].0) {
                    self.graph.nodes.get_mut(&k).unwrap().y += shift;
                }
            }
        }
    }

    /// Adds a bubble as the last branch of `parent`, or loose at `at`.
    pub fn insert(&mut self, ctx: &egui::Context, mut n: Node, parent: Option<Id>, at: Pos2) -> Id {
        self.checkpoint();
        (n.x, n.y) = (at.x, at.y);
        n.parent = parent.filter(|_| n.style != Style::Start);
        if let Some(p) = n.parent {
            n.y = self.graph.children(p).last().map_or(self.graph.nodes[&p].y, |k| self.graph.nodes[k].y + 1.0);
        }
        let id = self.graph.add(n);
        self.selected = Some(id);
        self.tidy(ctx, id);
        id
    }

    /// Moves a tree under a new parent, as its last branch.
    pub fn attach(&mut self, ctx: &egui::Context, child: Id, parent: Id) -> bool {
        if self.graph.nodes[&child].parent == Some(parent) {
            return false;
        }
        let last = self.graph.children(parent).last().map_or(self.graph.nodes[&parent].y, |k| self.graph.nodes[k].y + 1.0);
        let old = self.graph.nodes[&child].parent;
        if !self.graph.connect(child, parent) {
            self.say_error("A bubble cannot connect to its own branch, and START is always first.");
            return false;
        }
        self.graph.nodes.get_mut(&child).unwrap().y = last;
        if let Some(o) = old {
            self.tidy(ctx, o);
        }
        self.tidy(ctx, parent);
        true
    }

    pub fn canvas(&mut self, ui: &mut Ui) {
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let area = resp.rect;
        self.canvas_rect = area;
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.fit_next) {
            let all = self.graph.nodes.keys().fold(Rect::NOTHING, |r, i| r.union(self.world_rect(&ctx, *i)));
            self.view.fit(area, all, 1.15, 0.45);
            // A tall query starts at its top instead of shrinking until it cannot be read.
            if all.height() * self.view.zoom > area.height() {
                self.view.offset = vec2(30.0, 30.0) - all.min.to_vec2() * self.view.zoom;
                // While typing, the bubble that changed stays in view.
                if let Some(n) = self.look_at.take().and_then(|i| self.graph.nodes.get(&i)) {
                    let y = n.y * self.view.zoom + self.view.offset.y;
                    if y > area.height() * 0.8 {
                        self.view.offset.y -= y - area.height() * 0.6;
                    }
                }
            }
        }
        if resp.contains_pointer() && self.adder.is_none() {
            self.view.handle_wheel(ui, area, 0.2);
        }
        let v = self.view;
        let z = v.zoom;

        // Dotted grid.
        if z > 0.45 {
            let step = 28.0 * z;
            let start = area.min + vec2(v.offset.x.rem_euclid(step), v.offset.y.rem_euclid(step));
            let mut y = start.y;
            while y < area.bottom() {
                let mut x = start.x;
                while x < area.right() {
                    painter.circle_filled(pos2(x, y), 1.1, Color32::from_rgb(0xDD, 0xE3, 0xEC));
                    x += step;
                }
                y += step;
            }
        }

        let rects: Vec<(Id, Rect)> = self
            .graph
            .nodes
            .keys()
            .map(|i| {
                let r = self.world_rect(&ctx, *i);
                (*i, Rect::from_min_max(v.to_screen(area, r.min), v.to_screen(area, r.max)))
            })
            .collect();
        let by_id: std::collections::HashMap<Id, Rect> = rects.iter().copied().collect();
        let rect_of = |id: Id| by_id.get(&id).copied();
        let port_of = |r: Rect| r.right_center() + vec2(PORT * z.max(0.7), 0.0);
        let bubble_at = |p: Pos2, pad: f32| rects.iter().rev().find(|(_, r)| r.expand(pad).contains(p)).map(|r| r.0);
        let port_at = |p: Pos2| rects.iter().rev().find(|(_, r)| port_of(*r).distance(p) < (PORT + 4.0) * z.max(0.8)).map(|r| r.0);

        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());
        let hovered_port = pointer.and_then(port_at);
        let hovered = pointer.filter(|_| hovered_port.is_none()).and_then(|p| bubble_at(p, 0.0));

        // A small × in the middle of a wire cuts it.
        let cut = pointer.filter(|_| self.drag == Drag::None && hovered.is_none() && hovered_port.is_none()).and_then(|p| {
            self.graph.nodes.iter().find_map(|(i, n)| {
                let a = port_of(rect_of(n.parent?)?);
                let b = rect_of(*i)?.left_center();
                let m = a + (b - a) * 0.5;
                (m.distance(p) < 13.0).then_some((*i, m))
            })
        });

        // ---- pointer actions
        let primary = egui::PointerButton::Primary;
        if resp.drag_started() {
            let origin = ctx.input(|i| i.pointer.press_origin()).unwrap_or_default();
            self.drag = if !resp.drag_started_by(primary) {
                Drag::Pan
            } else if let Some(from) = port_at(origin) {
                Drag::Wire { from }
            } else if let Some(id) = bubble_at(origin, 0.0) {
                self.checkpoint();
                self.selected = Some(id);
                let n = &self.graph.nodes[&id];
                Drag::Bubble { id, from: pos2(n.x, n.y) }
            } else {
                Drag::Pan
            };
        }
        let mut target = None;
        match self.drag {
            Drag::Pan if resp.dragged() => self.view.offset += resp.drag_delta(),
            Drag::Bubble { id, from } if self.graph.nodes.contains_key(&id) => {
                let tree = self.graph.subtree(id);
                if resp.dragged() {
                    for i in &tree {
                        let n = self.graph.nodes.get_mut(i).unwrap();
                        n.x += resp.drag_delta().x / z;
                        n.y += resp.drag_delta().y / z;
                    }
                }
                let n = &self.graph.nodes[&id];
                if n.style != Style::Start
                    && let Some(p) = pointer
                {
                    // Snap to a bubble under the pointer, or one whose port our left edge touches.
                    let left = v.to_screen(area, pos2(n.x, n.y));
                    target = rects
                        .iter()
                        .rev()
                        .find(|(i, r)| !tree.contains(i) && (r.contains(p) || port_of(*r).distance(left) < 24.0 * z.max(0.7)))
                        .map(|r| r.0)
                        .filter(|t| n.parent != Some(*t));
                }
                let far = from.distance(pos2(n.x, n.y)) > PULL_OFF;
                if resp.drag_stopped() {
                    let parent = n.parent;
                    // Let go outside the canvas: bring the bubble back to where it can be seen.
                    if target.is_none() && (far || parent.is_none()) {
                        let r = self.world_rect(&ctx, id);
                        let seen = Rect::from_min_max(v.to_world(area, area.min), v.to_world(area, area.max)).shrink(16.0);
                        let by = vec2((seen.right() - r.right()).min(0.0), (seen.bottom() - r.bottom()).min(0.0));
                        let by = by + vec2((seen.left() - r.left() - by.x).max(0.0), (seen.top() - r.top() - by.y).max(0.0));
                        for i in &tree {
                            let n = self.graph.nodes.get_mut(i).unwrap();
                            (n.x, n.y) = (n.x + by.x, n.y + by.y);
                        }
                    }
                    if let Some(t) = target.take() {
                        self.attach(&ctx, id, t);
                    } else if far && parent.is_some() {
                        self.graph.nodes.get_mut(&id).unwrap().parent = None;
                        self.tidy(&ctx, parent.unwrap());
                    } else if parent.is_some() {
                        self.tidy(&ctx, id);
                    }
                }
            }
            Drag::Wire { from } => {
                target = pointer.and_then(|p| bubble_at(p, 8.0)).filter(|t| *t != from);
                if resp.drag_stopped() {
                    if let Some(t) = target.take() {
                        self.checkpoint();
                        self.attach(&ctx, t, from);
                    } else if let Some(p) = pointer {
                        self.adder = Some(Adder::new(p, Some(from), v.to_world(area, p)));
                    }
                }
            }
            _ => {}
        }
        let drag = self.drag;
        if resp.drag_stopped() {
            self.drag = Drag::None;
        }
        if resp.clicked() {
            self.editing = None;
            if let Some((id, _)) = cut {
                self.checkpoint();
                let n = self.graph.nodes.get_mut(&id).unwrap();
                n.x += 40.0;
                let old = n.parent.take();
                self.tidy(&ctx, id);
                if let Some(o) = old {
                    self.tidy(&ctx, o);
                }
            } else if let (Some(from), Some(p)) = (hovered_port, pointer) {
                self.selected = Some(from);
                self.adder = Some(Adder::new(p + vec2(14.0, -14.0), Some(from), v.to_world(area, p)));
            } else {
                self.selected = hovered;
                // The triangle on START runs that statement alone.
                if let (Some(id), Some(p)) = (hovered, pointer)
                    && self.graph.nodes[&id].style == Style::Start
                    && rect_of(id).is_some_and(|r| p.x < r.left() + 34.0 * z)
                {
                    self.run(Some(id));
                }
            }
        }
        if resp.double_clicked() {
            match (hovered, pointer) {
                (Some(id), _) if matches!(self.graph.nodes[&id].style, Style::Text | Style::Named) => {
                    self.checkpoint();
                    self.editing = Some((id, true));
                }
                (None, Some(p)) if hovered_port.is_none() && cut.is_none() => self.adder = Some(Adder::new(p, None, v.to_world(area, p))),
                _ => {}
            }
        }
        if resp.secondary_clicked() {
            self.selected = hovered;
        }
        if hovered_port.is_some() || cut.is_some() {
            ctx.set_cursor_icon(CursorIcon::PointingHand);
        } else if hovered.is_some() {
            ctx.set_cursor_icon(if drag == Drag::None { CursorIcon::Grab } else { CursorIcon::Grabbing });
        }

        // ---- paint
        let live: std::collections::HashSet<Id> = self.graph.nodes.keys().copied().filter(|i| self.graph.nodes[&self.graph.root(*i)].style == Style::Start).collect();
        for (i, n) in &self.graph.nodes {
            let (Some(p), Some(b)) = (n.parent.and_then(rect_of), rect_of(*i)) else { continue };
            let c = fill_of(&self.graph.nodes[&n.parent.unwrap()]);
            let pulled = matches!(drag, Drag::Bubble { id, from } if id == *i && from.distance(pos2(n.x, n.y)) > PULL_OFF);
            let c = if pulled { Color32::from_rgb(0xD6, 0xDB, 0xE2) } else { darken(c, 0.86) };
            wire(&painter, port_of(p), b.left_center(), Stroke::new((2.6 * z).max(1.0), c));
        }
        for (i, r) in &rects {
            if !r.expand(20.0).intersects(area) {
                continue;
            }
            let n = &self.graph.nodes[i];
            let mut fill = fill_of(n);
            if !live.contains(i) {
                // Not connected to a START: it will not run, so it looks faded.
                fill = fill.lerp_to_gamma(Color32::WHITE, 0.55);
            }
            let outline = if target == Some(*i) {
                Some(Stroke::new(4.0, Color32::from_rgb(0x12, 0xB8, 0x86)))
            } else if self.problems.iter().any(|p| p.0 == *i) {
                Some(Stroke::new(2.5, Color32::from_rgb(0xE0, 0x3E, 0x3E)))
            } else if self.selected == Some(*i) {
                Some(Stroke::new(3.0, INK))
            } else {
                None
            };
            if n.style == Style::Start {
                paint_bubble(&painter, *r, fill, "", FONT * z, false, outline);
                let c = r.left_center() + vec2(22.0 * z, 0.0);
                let k = 6.5 * z;
                painter.add(Shape::convex_polygon(vec![c + vec2(-k * 0.8, -k), c + vec2(k, 0.0), c + vec2(-k * 0.8, k)], INK, Stroke::NONE));
                painter.text(r.left_center() + vec2(38.0 * z, 0.0), Align2::LEFT_CENTER, "START", snapped(FONT * z), INK);
            } else {
                paint_bubble(&painter, *r, fill, &label(n), FONT * z, is_test(n), outline);
            }
            let port = port_of(*r);
            let hot = hovered_port == Some(*i) || drag == Drag::Wire { from: *i };
            painter.circle(port, if hot { PORT + 2.0 } else { PORT * 0.8 } * z.max(0.7), if hot { INK } else { Color32::WHITE }, Stroke::new(2.0, darken(fill, 0.8)));
            if hot || self.selected == Some(*i) {
                let (c, k) = (if hot { Color32::WHITE } else { INK }, 3.2 * z.max(0.7));
                painter.line_segment([port - vec2(k, 0.0), port + vec2(k, 0.0)], Stroke::new(1.6, c));
                painter.line_segment([port - vec2(0.0, k), port + vec2(0.0, k)], Stroke::new(1.6, c));
            }
        }
        if let (Drag::Wire { from }, Some(p)) = (drag, pointer)
            && let Some(r) = rect_of(from)
        {
            wire(&painter, port_of(r), p, Stroke::new(3.0, INK));
        }
        if let Some((_, m)) = cut {
            painter.circle(m, 9.0, Color32::from_rgb(0xE0, 0x3E, 0x3E), Stroke::new(2.0, Color32::WHITE));
            for s in [1.0, -1.0] {
                painter.line_segment([m + vec2(-3.2, -3.2 * s), m + vec2(3.2, 3.2 * s)], Stroke::new(1.8, Color32::WHITE));
            }
        }
        if self.graph.nodes.is_empty() {
            painter.text(area.center(), Align2::CENTER_CENTER, "Double-click anywhere to add your first bubble", FontId::proportional(17.0), MUTED);
        }

        // ---- typing straight into a value bubble
        if let Some((id, focus)) = self.editing {
            match (rect_of(id), self.graph.nodes.get_mut(&id)) {
                (Some(r), Some(n)) => {
                    let r = Rect::from_min_size(r.min, vec2(r.width().max(150.0), r.height().max(26.0)));
                    let e = ui.put(r, TextEdit::singleline(&mut n.word).font(FontId::proportional(14.0)).hint_text("column, 10 or 'text'"));
                    let e = named(e, "Text of this bubble");
                    if focus {
                        e.request_focus();
                        self.editing = Some((id, false));
                    } else if e.lost_focus() {
                        self.editing = None;
                        self.tidy(&ctx, id);
                    }
                }
                _ => self.editing = None,
            }
        }

        // ---- a word dragged in from the list
        if let Some(n) = self.dragged_in.clone()
            && let Some(p) = ctx.input(|i| i.pointer.latest_pos())
        {
            let over = bubble_at(p, 10.0);
            let w = width(&ctx, &n);
            let top = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("ghost")));
            if let Some(r) = over.and_then(rect_of) {
                top.rect_stroke(r.expand(3.0), r.height(), Stroke::new(4.0, Color32::from_rgb(0x12, 0xB8, 0x86)), StrokeKind::Outside);
            }
            paint_bubble(&top, Rect::from_center_size(p, vec2(w, BUBBLE_H)), fill_of(&n), &label(&n), FONT, is_test(&n), None);
            if ctx.input(|i| i.pointer.any_released()) {
                self.dragged_in = None;
                if area.contains(p) {
                    let at = v.to_world(area, p) - vec2(w / 2.0, 0.0);
                    self.insert(&ctx, n, over, at);
                }
            }
        }

        // ---- menu, hover help, keys
        if let Some(id) = hovered.filter(|_| drag == Drag::None && self.editing.is_none()) {
            let n = &self.graph.nodes[&id];
            let problem = self.problems.iter().find(|p| p.0 == id).map(|p| p.1.clone());
            let desc = if n.style == Style::Text { None } else { catalogue::find(&n.word).map(|i| catalogue::items()[i].desc.as_str()).filter(|d| !d.is_empty()) };
            if problem.is_some() || desc.is_some() {
                resp.clone().on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(320.0);
                    if let Some(p) = problem {
                        ui.colored_label(Color32::from_rgb(0xB4, 0x23, 0x18), p);
                    }
                    if let Some(d) = desc {
                        ui.label(d);
                    }
                });
            }
        }
        let click_world = pointer.map(|p| v.to_world(area, p));
        resp.context_menu(|ui| match self.selected {
            Some(id) if self.graph.nodes.contains_key(&id) => {
                if ui.button("Add a branch").clicked() {
                    let p = rect_of(id).map_or(area.center(), |r| r.right_top());
                    self.adder = Some(Adder::new(p + vec2(20.0, 0.0), Some(id), Pos2::ZERO));
                    ui.close();
                }
                if ui.button("Duplicate with branches").clicked() {
                    self.duplicate(ui.ctx(), id);
                    ui.close();
                }
                if self.graph.nodes[&id].parent.is_some() && ui.button("Disconnect").clicked() {
                    self.checkpoint();
                    self.graph.nodes.get_mut(&id).unwrap().parent = None;
                    self.graph.nodes.get_mut(&id).unwrap().x += 60.0;
                    self.tidy(ui.ctx(), id);
                    ui.close();
                }
                ui.separator();
                if ui.button("Delete this bubble").clicked() {
                    self.delete(ui.ctx(), id, false);
                    ui.close();
                }
                if ui.button("Delete with branches").clicked() {
                    self.delete(ui.ctx(), id, true);
                    ui.close();
                }
            }
            _ => {
                if ui.button("Add a bubble").clicked() {
                    self.adder = Some(Adder::new(ui.min_rect().min, None, click_world.unwrap_or_default()));
                    ui.close();
                }
                if ui.button("Zoom to fit").clicked() {
                    self.fit_next = true;
                    ui.close();
                }
            }
        });
        if !ctx.egui_wants_keyboard_input() && self.adder.is_none() {
            if let Some(id) = self.selected.filter(|i| self.graph.nodes.contains_key(i)) {
                if ctx.input(|i| i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace)) {
                    self.delete(&ctx, id, false);
                } else if ctx.input(|i| i.modifiers.command && i.key_pressed(Key::D)) {
                    self.duplicate(&ctx, id);
                } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Tab)) {
                    let p = rect_of(id).map_or(area.center(), |r| r.right_top());
                    self.adder = Some(Adder::new(p + vec2(20.0, 0.0), Some(id), Pos2::ZERO));
                }
            }
        }
    }

    pub fn delete(&mut self, ctx: &egui::Context, id: Id, tree: bool) {
        self.checkpoint();
        let parent = self.graph.nodes[&id].parent;
        if tree { self.graph.remove_tree(id) } else { self.graph.remove(id) }
        self.selected = parent;
        if let Some(p) = parent {
            self.tidy(ctx, p);
        }
    }

    pub fn duplicate(&mut self, ctx: &egui::Context, id: Id) {
        self.checkpoint();
        let mut ids = std::collections::HashMap::new();
        for old in self.graph.subtree(id) {
            let mut n = self.graph.nodes[&old].clone();
            n.y += 0.5;
            if let Some(p) = n.parent.and_then(|p| ids.get(&p)) {
                n.parent = Some(*p);
            }
            ids.insert(old, self.graph.add(n));
        }
        self.selected = ids.get(&id).copied();
        self.tidy(ctx, ids[&id]);
    }
}
