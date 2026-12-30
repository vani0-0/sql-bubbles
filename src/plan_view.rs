//! Draws execution plans as connected bubbles: rows flow from the right to the result on the left.
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, pos2, vec2};

use crate::{
    app::{ACTION, App, BAD, INK, MUTED},
    canvas::{View, paint_bubble, snapped, text_width, wire},
    plan::{Group, Plan, Step, count, explain},
};

const H: f32 = 34.0;
/// Height of one step: the bubble, its work bar and two lines of text.
const ROW: f32 = 104.0;
const GAP: f32 = 92.0;
const HEAD: f32 = 34.0;

#[derive(Default)]
pub struct PlanView {
    pub plans: Vec<Plan>,
    /// The SQL the plans belong to.
    pub sql: String,
    pub actual: bool,
    pub undone: bool,
    pub error: Option<String>,
    /// Plan and step.
    pub picked: Option<(usize, usize)>,
    pub view: View,
    pub fit: bool,
    pub waiting: bool,
    /// Where each step was drawn, for clicks.
    pub spots: Vec<(usize, usize, Rect)>,
}

fn colour(g: Group) -> Color32 {
    match g {
        Group::Result => Color32::from_rgb(0xFF, 0xBF, 0x00),
        Group::Read => Color32::from_rgb(0x4C, 0x97, 0xFF),
        Group::Join => Color32::from_rgb(0x99, 0x66, 0xFF),
        Group::Sort => Color32::from_rgb(0xFF, 0x8C, 0x1A),
        Group::Summarise => Color32::from_rgb(0x59, 0xC0, 0x59),
        Group::Change => Color32::from_rgb(0xE0, 0x5A, 0x7A),
        Group::Other => Color32::from_rgb(0x8A, 0x9B, 0xAE),
    }
}

const LEGEND: [(Group, &str); 6] = [(Group::Read, "Read"), (Group::Join, "Combine"), (Group::Sort, "Sort or limit"), (Group::Summarise, "Summarise"), (Group::Change, "Change"), (Group::Other, "Other")];

fn rows_text(n: f64) -> String {
    let t = count(n);
    if t == "1" { "1 row".into() } else { format!("{t} rows") }
}

fn percent(x: f64) -> String {
    let p = x * 100.0;
    if p > 0.0 && p < 1.0 { "under 1%".into() } else { format!("{p:.0}%") }
}

fn lines(s: &Step) -> [String; 2] {
    if s.group == Group::Result {
        return [String::new(), String::new()];
    }
    let object = if s.object.chars().count() > 38 { s.object.chars().take(36).collect::<String>() + "…" } else { s.object.clone() };
    [object, format!("{} of the work", percent(s.share))]
}

/// Places every step; returns the rectangles and the bottom edge.
fn place(ctx: &egui::Context, p: &Plan, top: f32) -> (Vec<Rect>, f32) {
    fn go(ctx: &egui::Context, p: &Plan, i: usize, x: f32, y: &mut f32, out: &mut [Rect]) -> f32 {
        let s = &p.steps[i];
        let [a, b] = lines(s);
        let w = (text_width(ctx, &s.name, 15.0) + 34.0).max(text_width(ctx, &a, 12.5)).max(text_width(ctx, &b, 12.5)).max(90.0);
        let mid = if s.kids.is_empty() {
            *y += ROW;
            *y - ROW
        } else {
            let at: Vec<f32> = s.kids.iter().map(|k| go(ctx, p, *k, x + w + GAP, y, out)).collect();
            (at[0] + at[at.len() - 1]) / 2.0
        };
        out[i] = Rect::from_min_size(pos2(x, mid), vec2(w, H));
        mid
    }
    let mut out = vec![Rect::NOTHING; p.steps.len()];
    let mut y = top + HEAD;
    go(ctx, p, 0, 0.0, &mut y, &mut out);
    (out, y)
}

impl App {
    pub fn plan_ui(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            let ready = !self.running;
            if ui.add_enabled(ready, egui::Button::new(RichText::new("Show the plan").color(Color32::WHITE)).fill(ACTION)).on_hover_text("Ctrl+L. The server only explains the query. Nothing runs.").clicked() {
                self.ask_plan(false);
            }
            if ui.add_enabled(ready, egui::Button::new("Run and measure")).on_hover_text("Runs the query and shows how many rows each step really handled.").clicked() {
                self.ask_plan(true);
            }
            if ui.button("Zoom to fit").clicked() {
                self.plan.fit = true;
            }
            if self.plan.waiting {
                ui.spinner();
                ui.label("Asking the server…");
            } else if !self.plan.plans.is_empty() {
                let what = match (self.plan.actual, self.plan.undone) {
                    (false, _) => "Estimate, nothing was run",
                    (true, true) => "Measured in safe mode",
                    (true, false) => "Measured",
                };
                ui.colored_label(MUTED, what);
            }
            ui.separator();
            for (g, t) in LEGEND {
                // Dot and word stay together when the row wraps.
                let (r, _) = ui.allocate_exact_size(vec2(text_width(ui.ctx(), t, 13.5) + 20.0, 28.0), Sense::hover());
                ui.painter().circle_filled(r.left_center() + vec2(6.0, 0.0), 6.0, colour(g));
                ui.painter().text(r.left_center() + vec2(17.0, 0.0), Align2::LEFT_CENTER, t, FontId::proportional(13.5), MUTED);
            }
        });
        if !self.plan.plans.is_empty() && self.plan.sql != self.sql {
            ui.colored_label(BAD, "The query has changed since this plan was made. Ask for the plan again.");
        }
        if let Some(e) = &self.plan.error {
            ui.add(egui::Label::new(RichText::new(format!("Could not get a plan: {e}")).color(BAD)).wrap());
        }
        ui.add_space(4.0);
        let (resp, painter) = ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
        let area = resp.rect;
        let ctx = ui.ctx().clone();
        let pv = &mut self.plan;
        if pv.plans.is_empty() {
            if pv.error.is_none() && !pv.waiting {
                painter.text(area.center() - vec2(0.0, 14.0), Align2::CENTER_CENTER, "An execution plan shows how the server gets your result, step by step.", FontId::proportional(17.0), INK);
                painter.text(area.center() + vec2(0.0, 14.0), Align2::CENTER_CENTER, "Press Show the plan. It does not run the query.", FontId::proportional(14.5), MUTED);
            }
            return;
        }
        let mut top = 0.0;
        let mut all = Rect::NOTHING;
        let mut placed = Vec::new();
        for p in &pv.plans {
            let (r, bottom) = place(&ctx, p, top);
            all = r.iter().fold(all, |a, r| a.union(*r)).union(Rect::from_min_max(pos2(0.0, top), pos2(200.0, bottom - 24.0)));
            placed.push((top, r));
            top = bottom + 16.0;
        }
        if std::mem::take(&mut pv.fit) {
            pv.view.fit(area, all, 1.1, 0.6);
            if all.height() * pv.view.zoom > area.height() {
                pv.view.offset.y = 20.0 - all.top() * pv.view.zoom;
            }
            if all.width() * pv.view.zoom > area.width() {
                pv.view.offset.x = 20.0 - all.left() * pv.view.zoom;
            }
        }
        if resp.contains_pointer() {
            pv.view.handle_wheel(ui, area, 0.2);
        }
        if resp.dragged() {
            pv.view.offset += resp.drag_delta();
        }
        let (v, z) = (pv.view, pv.view.zoom);
        let at = |p: Pos2| v.to_screen(area, p);
        pv.spots.clear();
        for (pi, (p, (top, rects))) in pv.plans.iter().zip(&placed).enumerate() {
            let sql: String = p.sql.split_whitespace().collect::<Vec<_>>().join(" ");
            let sql = if sql.chars().count() > 110 { sql.chars().take(108).collect::<String>() + "…" } else { sql };
            let head = if pv.plans.len() > 1 { format!("{}.  {sql}", pi + 1) } else { sql };
            painter.text(at(pos2(0.0, *top)), Align2::LEFT_TOP, head, snapped(13.0 * z), MUTED);
            let most = p.steps.iter().map(|s| s.share).fold(0.0, f64::max);
            for (i, s) in p.steps.iter().enumerate() {
                for k in &s.kids {
                    let kid = &p.steps[*k];
                    let n = kid.rows.unwrap_or(kid.est_rows);
                    let (a, b) = (at(rects[i].right_center()), at(rects[*k].left_center()));
                    // Thicker wires carry more rows.
                    let thick = (1.5 + (n.max(1.0).log10() as f32) * 1.6).min(14.0);
                    let grey = Color32::from_rgb(0xB4, 0xBF, 0xCD);
                    wire(&painter, a + vec2(9.0 * z, 0.0), b, Stroke::new((thick * z).max(1.0), grey));
                    let t = (5.0 + thick * 0.4) * z;
                    painter.add(Shape::convex_polygon(vec![a + vec2(1.0, 0.0), a + vec2(12.0 * z, -t), a + vec2(12.0 * z, t)], grey, Stroke::NONE));
                    // The label sits just before the step the rows come from.
                    painter.text(b + vec2(-6.0 * z, -4.0 * z - thick * z / 2.0), Align2::RIGHT_BOTTOM, rows_text(n), snapped(12.0 * z), INK);
                }
            }
            for (i, (s, r)) in p.steps.iter().zip(rects).enumerate() {
                let r = Rect::from_min_max(at(r.min), at(r.max));
                let picked = pv.picked == Some((pi, i));
                let ring = if picked {
                    Some(Stroke::new(3.0, INK))
                } else if s.share > 0.0 && s.share == most && most > 0.3 {
                    Some(Stroke::new(2.5, Color32::from_rgb(0xE0, 0x3E, 0x3E)))
                } else {
                    None
                };
                paint_bubble(&painter, r, colour(s.group), &s.name, 15.0 * z, false, ring);
                pv.spots.push((pi, i, r));
                if !s.warnings.is_empty() {
                    let c = r.right_top() + vec2(-4.0 * z, 0.0);
                    painter.circle(c, 9.0 * z, BAD, Stroke::new(1.5, Color32::WHITE));
                    painter.text(c, Align2::CENTER_CENTER, "!", snapped(13.0 * z), Color32::WHITE);
                }
                if s.group == Group::Result {
                    if let Some(ms) = p.ms {
                        painter.text(r.center_bottom() + vec2(0.0, 6.0 * z), Align2::CENTER_TOP, format!("{ms:.0} ms"), snapped(12.5 * z), MUTED);
                    }
                    continue;
                }
                let bar = Rect::from_min_size(r.left_bottom() + vec2(12.0 * z, 7.0 * z), vec2(r.width() - 24.0 * z, 5.0 * z));
                painter.rect_filled(bar, 3.0 * z, Color32::from_rgb(0xE3, 0xE8, 0xEF));
                let full = Rect::from_min_size(bar.min, vec2(bar.width() * s.share as f32, bar.height()));
                painter.rect_filled(full, 3.0 * z, if s.share > 0.3 { Color32::from_rgb(0xE0, 0x3E, 0x3E) } else { Color32::from_rgb(0x6B, 0x7A, 0x90) });
                let [a, b] = lines(s);
                let mut y = 15.0;
                for (t, c) in [(a, INK), (b, MUTED)] {
                    if !t.is_empty() {
                        painter.text(r.center_bottom() + vec2(0.0, y * z), Align2::CENTER_TOP, t, snapped(12.5 * z), c);
                        y += 16.0;
                    }
                }
            }
        }
        let over = resp.hover_pos().and_then(|p| pv.spots.iter().find(|s| s.2.expand2(vec2(0.0, 4.0)).contains(p)).map(|s| (s.0, s.1)));
        if resp.clicked() {
            pv.picked = over;
        }
        if let Some((a, b)) = over {
            let s = &pv.plans[a].steps[b];
            let t = if s.group == Group::Result { "The finished result of your statement." } else { explain(&s.name) };
            if !t.is_empty() {
                resp.on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(320.0);
                    ui.label(t);
                });
            }
        }
    }

    /// The right-hand panel while a plan is on screen.
    pub fn plan_details(&mut self, ui: &mut Ui) {
        let picked = self.plan.picked.and_then(|(a, b)| Some((self.plan.plans.get(a)?, self.plan.plans.get(a)?.steps.get(b)?)));
        let Some((_, s)) = picked.filter(|(_, s)| s.group != Group::Result) else {
            ui.label(RichText::new("How to read a plan").size(17.0));
            for t in [
                "Start on the right, where tables are read. Rows flow left along the wires until they become your result.",
                "A thicker wire carries more rows. The number on it is the row count.",
                "The bar under a bubble shows its share of the work. The red ring marks the most expensive step, so look there first.",
                "Click a bubble to see what it does.",
            ] {
                ui.label(t);
                ui.add_space(2.0);
            }
            for i in self.plan.plans.iter().flat_map(|p| p.steps.iter().take(1).flat_map(|s| &s.warnings).chain(&p.ideas)) {
                ui.separator();
                ui.add(egui::Label::new(i).wrap());
            }
            return;
        };
        ui.label(RichText::new(&s.name).size(19.0));
        if !s.object.is_empty() {
            ui.colored_label(MUTED, &s.object);
        }
        let t = explain(&s.name);
        if !t.is_empty() {
            ui.label(t);
        }
        for w in &s.warnings {
            ui.colored_label(BAD, w);
        }
        ui.separator();
        let mut facts = vec![("Share of the work", percent(s.share)), ("Rows expected", count(s.est_rows))];
        if let Some(r) = s.rows {
            facts.push(("Rows it really had", count(r)));
        }
        if let Some(ms) = s.ms {
            facts.push(("Time, with the steps feeding it", format!("{ms:.1} ms")));
        }
        for (k, v) in facts.iter().map(|(k, v)| (*k, v.as_str())).chain(s.details.iter().map(|(k, v)| (k.as_str(), v.as_str()))) {
            ui.colored_label(MUTED, k);
            ui.add(egui::Label::new(v).wrap());
        }
    }
}
