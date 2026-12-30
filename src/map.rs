//! The keyword map: every word the app knows, as one big branching picture.
use std::collections::HashSet;

use eframe::egui::{self, Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

use crate::{
    app::{App, INK, MUTED, named},
    canvas::{View, color, darken, paint_bubble, snapped, text_on, text_width, wire_to},
    catalogue::{CATEGORIES, Item, YOUR_DATA, items},
};

const ROW: f32 = 34.0;
const PILL: f32 = 26.0;
const ROOT: Rect = Rect { min: pos2(-75.0, -37.0), max: pos2(75.0, 37.0) };

#[derive(Default)]
pub struct Map {
    pub view: View,
    pub open_cats: HashSet<usize>,
    /// Groups with many words stay closed until asked for.
    pub open_groups: HashSet<(usize, String)>,
    pub all_dialects: bool,
    pub search: String,
    pub picked: Option<usize>,
    pub fit: bool,
    anchor: Option<(usize, Pos2)>,
    layout: Layout,
    key: String,
}

struct Layout {
    cats: Vec<CatBox>,
    size: Rect,
    words: usize,
}
impl Default for Layout {
    fn default() -> Self {
        Self { cats: Vec::new(), size: Rect::NOTHING, words: 0 }
    }
}
struct CatBox {
    cat: usize,
    rect: Rect,
    count: usize,
    left: bool,
    groups: Vec<GroupBox>,
}
struct GroupBox {
    name: String,
    rect: Rect,
    count: usize,
    open: bool,
    words: Vec<(usize, Rect, bool)>,
}

impl App {
    fn map_shows(&self, it: &Item) -> bool {
        let q = self.map.search.trim().to_uppercase();
        it.cat != YOUR_DATA && (self.map.all_dialects || it.dialects & self.dialect().bit() != 0) && (q.is_empty() || it.name.to_uppercase().contains(&q))
    }

    /// SQL sits in the middle, with categories branching to both sides.
    fn build_map(&self, ctx: &egui::Context) -> Layout {
        let searching = !self.map.search.trim().is_empty();
        let mut l = Layout::default();
        let mut sides: [Vec<(CatBox, f32)>; 2] = Default::default();
        for cat in 0..YOUR_DATA {
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            for (i, it) in items().iter().enumerate().filter(|(_, it)| it.cat == cat && self.map_shows(it)) {
                match groups.last_mut() {
                    Some(g) if g.0 == it.group => g.1.push(i),
                    _ => groups.push((it.group.clone(), vec![i])),
                }
            }
            let count: usize = groups.iter().map(|g| g.1.len()).sum();
            if count == 0 {
                continue;
            }
            l.words += count;
            // Bigger categories get taller lanes, so the whole map stays roughly square.
            let lane_height = ((count as f32).sqrt() * 105.0).max(1100.0);
            let mut boxes = Vec::new();
            let mut height: f32 = 44.0;
            if self.map.open_cats.contains(&cat) || (searching && count <= 400) {
                // Groups stack downwards and start a new lane when the stack gets tall.
                let (mut lane_x, mut lane_right, mut y) = (520.0, 0.0, 0.0);
                for (name, words) in groups {
                    let open = words.len() <= 40 || searching || self.map.open_groups.contains(&(cat, name.clone()));
                    let rows = match words.len() {
                        _ if !open => 1,
                        n if n <= 14 => n,
                        n => ((n as f32).sqrt() * 1.5).ceil() as usize,
                    };
                    let h = (rows as f32 * ROW).max(44.0);
                    if y > 0.0 && y + h > lane_height {
                        (lane_x, y) = (lane_right + 90.0, 0.0);
                    }
                    let gw = text_width(ctx, &name, 14.0).max(60.0) + 62.0;
                    let rect = Rect::from_min_size(pos2(lane_x, y + h / 2.0 - 18.0), vec2(gw, 36.0));
                    let mut placed = Vec::new();
                    let mut x = rect.right() + 60.0;
                    for (c, chunk) in words.chunks(rows).enumerate().filter(|_| open) {
                        let w = chunk.iter().map(|i| text_width(ctx, &items()[*i].name, 13.0) + 24.0).fold(50.0, f32::max);
                        for (r, i) in chunk.iter().enumerate() {
                            placed.push((*i, Rect::from_min_size(pos2(x, y + r as f32 * ROW + 4.0), vec2(w, PILL)), c == 0));
                        }
                        x += w + 10.0;
                    }
                    lane_right = f32::max(lane_right, x);
                    boxes.push(GroupBox { name, rect, count: words.len(), open, words: placed });
                    y += h + 16.0;
                    height = height.max(y - 16.0);
                }
            }
            let rect = Rect::from_min_size(pos2(200.0, height / 2.0 - 22.0), vec2(210.0, 44.0));
            sides[(cat >= 9) as usize].push((CatBox { cat, rect, count, left: cat >= 9, groups: boxes }, height));
        }
        for side in sides {
            let mut y = -side.iter().map(|c| c.1 + 22.0).sum::<f32>() / 2.0;
            for (mut c, h) in side {
                let left = c.left;
                let place = |r: Rect| {
                    let r = r.translate(vec2(0.0, y));
                    if left { Rect::from_min_max(pos2(-r.right(), r.top()), pos2(-r.left(), r.bottom())) } else { r }
                };
                c.rect = place(c.rect);
                l.size = l.size.union(c.rect);
                for g in &mut c.groups {
                    g.rect = place(g.rect);
                    l.size = l.size.union(g.rect);
                    for w in &mut g.words {
                        w.1 = place(w.1);
                        l.size = l.size.union(w.1);
                    }
                }
                l.cats.push(c);
                y += h + 22.0;
            }
        }
        l.size = l.size.union(ROOT);
        l
    }

    pub fn map_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            named(ui.add(egui::TextEdit::singleline(&mut self.map.search).hint_text("Search every word").desired_width(220.0)), "Search every word");
            if ui.button("Open all").clicked() {
                self.map.open_cats = (0..CATEGORIES.len()).collect();
                self.map.open_groups = items().iter().map(|i| (i.cat, i.group.clone())).collect();
                self.map.fit = true;
            }
            if ui.button("Close all").clicked() {
                self.map.open_cats.clear();
                self.map.open_groups.clear();
                self.map.fit = true;
            }
            if ui.button("Zoom to fit").clicked() {
                self.map.fit = true;
            }
            ui.checkbox(&mut self.map.all_dialects, "Every dialect");
            ui.colored_label(MUTED, format!("{} words", self.map.layout.words));
        });
        ui.add_space(4.0);
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let area = resp.rect;

        let mut open: Vec<_> = self.map.open_cats.iter().copied().collect();
        open.sort_unstable();
        let key = format!("{open:?}{}{}{:?}{}", self.map.open_groups.len(), self.map.all_dialects, self.dialect(), self.map.search);
        if key != self.map.key {
            // Keep the picture still when a box opens; refit when the search changes.
            if self.map.key.is_empty() || !self.map.search.is_empty() {
                self.map.fit = true;
            }
            self.map.layout = self.build_map(ui.ctx());
            // The box that was clicked stays under the pointer.
            if let Some((cat, was)) = self.map.anchor.take()
                && let Some(c) = self.map.layout.cats.iter().find(|c| c.cat == cat)
            {
                self.map.view.offset += (was - c.rect.center()) * self.map.view.zoom;
            }
            self.map.key = key;
        }
        if std::mem::take(&mut self.map.fit) {
            self.map.view.fit(area, self.map.layout.size, 1.1, 0.02);
        }
        if resp.contains_pointer() {
            self.map.view.handle_wheel(ui, area, 0.02);
        }
        if resp.dragged() {
            self.map.view.offset += resp.drag_delta();
        }
        let v = self.map.view;
        let z = v.zoom;
        let on = |r: Rect| Rect::from_min_max(v.to_screen(area, r.min), v.to_screen(area, r.max));
        let hover = resp.hover_pos();
        let click = resp.interact_pointer_pos().filter(|_| resp.clicked());
        let hit = |r: Rect, p: Option<Pos2>| p.is_some_and(|p| r.contains(p));
        let (mut toggle_cat, mut toggle_group, mut pick) = (None, None, None);

        let l = &self.map.layout;
        let root = on(ROOT);
        for c in &l.cats {
            let fill = color(c.cat);
            let r = on(c.rect);
            // Wires leave on the outer side, so the left half is mirrored.
            let (out, into): (fn(Rect) -> Pos2, fn(Rect) -> Pos2) = if c.left { (|r| r.left_center(), |r| r.right_center()) } else { (|r| r.right_center(), |r| r.left_center()) };
            wire_to(&painter, out(root), into(r), Stroke::new((3.0 * z).max(0.6), darken(fill, 0.9)), c.left);
            for g in &c.groups {
                let gr = on(g.rect);
                wire_to(&painter, out(r), into(gr), Stroke::new((2.4 * z).max(0.5), darken(fill, 0.9)), c.left);
                for (i, wr, first) in &g.words {
                    let wr = on(*wr);
                    if *first {
                        wire_to(&painter, out(gr), into(wr), Stroke::new((1.4 * z).max(0.3), fill.gamma_multiply(0.7)), c.left);
                    }
                    if !wr.intersects(area) {
                        continue;
                    }
                    let name = &items()[*i].name;
                    let hot = hit(wr, hover);
                    let picked = self.map.picked == Some(*i);
                    if 13.0 * z < 4.0 {
                        painter.rect_filled(wr, wr.height() / 2.0, fill);
                    } else {
                        let soft = if hot || picked { fill } else { fill.lerp_to_gamma(Color32::WHITE, 0.72) };
                        painter.rect(wr, wr.height() / 2.0, soft, Stroke::new(if picked { 2.5 } else { 1.0 }, if picked { INK } else { fill }), egui::StrokeKind::Inside);
                        painter.text(wr.center(), Align2::CENTER_CENTER, name, snapped(13.0 * z), text_on(soft));
                    }
                    if hit(wr, click) {
                        pick = Some(*i);
                    }
                    if hot {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
                if gr.intersects(area) {
                    paint_bubble(&painter, gr, fill, &if g.open { g.name.clone() } else { format!("{}  +{}", g.name, g.count) }, 14.0 * z, false, None);
                }
                if g.count > 40 && hit(gr, click) {
                    toggle_group = Some(((c.cat, g.name.clone()), c.rect.center()));
                }
            }
            painter.rect(r, 14.0 * z, fill, Stroke::new(1.0, darken(fill, 0.78)), egui::StrokeKind::Inside);
            if 15.0 * z >= 4.0 {
                let t = CATEGORIES[c.cat].name;
                painter.text(r.center() - vec2(0.0, 7.0 * z), Align2::CENTER_CENTER, t, snapped(15.0 * z), text_on(fill));
                painter.text(r.center() + vec2(0.0, 10.0 * z), Align2::CENTER_CENTER, format!("{} words", c.count), snapped(11.0 * z), text_on(fill));
            }
            if hit(r, click) {
                toggle_cat = Some((c.cat, c.rect.center()));
            }
            if hit(r, hover) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        paint_bubble(&painter, root, Color32::from_rgb(0xFF, 0xBF, 0x00), "SQL", 24.0 * z, false, None);

        if l.words == 0 {
            painter.text(area.center(), Align2::CENTER_CENTER, "No word matches that search.", egui::FontId::proportional(16.0), MUTED);
        }
        if let Some((c, at)) = toggle_cat {
            self.map.anchor = Some((c, at));
            if !self.map.open_cats.remove(&c) {
                self.map.open_cats.insert(c);
            }
        }
        if let Some((g, at)) = toggle_group {
            self.map.anchor = Some((g.0, at));
            if !self.map.open_groups.remove(&g) {
                self.map.open_groups.insert(g);
            }
        }
        if pick.is_some() {
            self.map.picked = pick;
        }
        if resp.double_clicked()
            && let Some(i) = self.map.picked.filter(|_| pick.is_some())
        {
            self.put_on_canvas(ui.ctx(), i);
        }
    }
}
