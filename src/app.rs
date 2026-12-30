//! Window layout: word list, canvas or map, details, SQL and results.
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Button, Color32, ComboBox, FontFamily, FontId, Frame, Key, Layout, Margin, Panel, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, pos2,
    text::{LayoutJob, TextFormat},
    vec2,
};
use serde::{Deserialize, Serialize};

use crate::{
    canvas::{BUBBLE_H, Drag, View, color, darken, fill_of, label, paint_bubble, text_width, width},
    catalogue::{self, CATEGORIES, Dialect, Style, YOUR_DATA, items},
    db::{Config, Db, Event, Info, Kind, Outcome, Request, Table},
    map::Map,
    parse,
    plan_view::PlanView,
    sql::{GAP, Graph, Id, Node, quote_ident},
};

pub const INK: Color32 = Color32::from_rgb(0x1F, 0x29, 0x37);
pub const MUTED: Color32 = Color32::from_rgb(0x5B, 0x67, 0x78);
const LINE: Color32 = Color32::from_rgb(0xDD, 0xE2, 0xEA);
const PANEL: Color32 = Color32::from_rgb(0xF5, 0xF7, 0xFA);
pub const ACTION: Color32 = Color32::from_rgb(0x1D, 0x5F, 0xD1);
pub const BAD: Color32 = Color32::from_rgb(0xB4, 0x23, 0x18);
const GOOD: Color32 = Color32::from_rgb(0x0B, 0x6E, 0x4F);

pub const EXAMPLES: [(&str, &str); 7] = [
    ("Filter and sort customers", "#START\n SELECT\n  'FirstName\n  'Country\n  'Score\n FROM\n  'Sales.Customers\n WHERE\n  >\n   'Score\n   '400\n ORDER BY\n  'Score\n   DESC"),
    ("Total sales per product (JOIN, GROUP BY)", "#START\n SELECT\n  'p.Product\n  SUM | TotalSales\n   'o.Sales\n FROM\n  'Sales.Orders\n   AS\n    'o\n LEFT JOIN\n  'Sales.Products\n   AS\n    'p\n  ON\n   =\n    'o.ProductID\n    'p.ProductID\n GROUP BY\n  'p.Product\n ORDER BY\n  'TotalSales\n   DESC"),
    ("Running total (window function)", "#START\n SELECT\n  'OrderID\n  'OrderDate\n  'Sales\n  SUM | RunningTotal\n   'Sales\n   OVER\n    PARTITION BY\n     'ProductID\n    ORDER BY\n     'OrderDate\n    ROWS BETWEEN\n     UNBOUNDED PRECEDING\n     CURRENT ROW\n FROM\n  'Sales.Orders"),
    ("Rank and compare with the previous row", "#START\n SELECT\n  'OrderID\n  'Sales\n  RANK | SalesRank\n   OVER\n    ORDER BY\n     'Sales\n      DESC\n  LAG | PreviousSales\n   'Sales\n   '1\n   '0\n   OVER\n    ORDER BY\n     'OrderDate\n FROM\n  'Sales.Orders"),
    ("CASE: label the sales", "#START\n SELECT\n  'OrderID\n  'Sales\n  CASE | Size\n   WHEN\n    >\n     'Sales\n     '50\n    ''High'\n   WHEN\n    >\n     'Sales\n     '20\n    ''Medium'\n   ELSE\n    ''Low'\n FROM\n  'Sales.Orders"),
    ("CTE: customers above average", "#START\n WITH\n  =CustomerSales\n   SELECT\n    'CustomerID\n    SUM | Total\n     'Sales\n   FROM\n    'Sales.Orders\n   GROUP BY\n    'CustomerID\n SELECT\n  *\n FROM\n  'CustomerSales\n WHERE\n  >\n   'Total\n   #SUBQUERY\n    SELECT\n     AVG\n      'Total\n    FROM\n     'CustomerSales"),
    ("Add a row, then read it back", "#START\n INSERT INTO\n  'Sales.Customers\n  ( , )\n   'CustomerID\n   'FirstName\n   'Country\n VALUES\n  '99\n  ''Ada'\n  ''UK'\n#START\n SELECT\n  *\n FROM\n  'Sales.Customers"),
];

/// The "add a branch" box.
pub struct Adder {
    pub at: Pos2,
    pub parent: Option<Id>,
    pub world: Pos2,
    pub query: String,
    pub focus: bool,
    pub index: usize,
}
impl Adder {
    pub fn new(at: Pos2, parent: Option<Id>, world: Pos2) -> Self {
        Self { at, parent, world, query: String::new(), focus: true, index: 0 }
    }
}

#[derive(Clone, PartialEq)]
pub enum Status {
    Offline,
    Connecting,
    Online(String),
}

/// What fills the middle of the window.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub enum Main {
    #[default]
    Build,
    Plan,
    Map,
}

/// The bubbles, and the SQL as it was typed when it came from typing.
type Moment = (Graph, Option<String>);

struct Confirm {
    batches: Vec<String>,
    /// Run and measure instead of only run.
    measure: bool,
    why: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Saved {
    graph: Graph,
    config: Config,
    dialect: Option<Dialect>,
    typed: Option<String>,
}

pub struct App {
    pub graph: Graph,
    undo: Vec<Moment>,
    redo: Vec<Moment>,
    pub selected: Option<Id>,
    pub editing: Option<(Id, bool)>,
    pub drag: Drag,
    pub view: View,
    pub canvas_rect: Rect,
    pub fit_next: bool,
    pub adder: Option<Adder>,
    pub dragged_in: Option<Node>,
    pub problems: Vec<(Id, String)>,
    pub map: Map,
    pub main: Main,
    pub plan: PlanView,
    dialect: Dialect,
    /// The SQL written from the bubbles, and the bubbles it was written from.
    pub sql: String,
    drawn: Option<(Graph, Dialect)>,
    /// What the SQL box holds when its text came from typing.
    pub typed: Option<String>,
    pub type_error: Option<String>,
    /// The typing so far is one undo step.
    typing: bool,
    /// The bubble to keep in view after the next fit.
    pub look_at: Option<Id>,

    palette_cat: usize,
    palette_search: String,

    db: Db,
    pub config: Config,
    pub status: Status,
    pub info: Info,
    show_connect: bool,
    connect_error: Option<String>,
    pub safe: bool,
    pub running: bool,
    pub outcome: Option<Outcome>,
    result_tab: usize,
    note: Option<(String, bool, Instant)>,
    confirm: Option<Confirm>,

    save_to: Option<PathBuf>,
    saved: Moment,
    last_save: Instant,
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Light);
    // Segoe UI ships with Windows; elsewhere the built-in font is used.
    let mut fonts = egui::FontDefinitions::default();
    for (name, file) in [("ui", "C:/Windows/Fonts/seguisb.ttf"), ("ui-symbols", "C:/Windows/Fonts/seguisym.ttf")] {
        if let Ok(b) = std::fs::read(file) {
            fonts.font_data.insert(name.into(), egui::FontData::from_owned(b).into());
            let list = fonts.families.entry(FontFamily::Proportional).or_default();
            if name == "ui" { list.insert(0, name.into()) } else { list.push(name.into()) }
        }
    }
    ctx.set_fonts(fonts);
    ctx.all_styles_mut(|s| {
        // The app has one light look, whatever the system theme is.
        s.visuals = egui::Visuals::light();
        for (_, f) in s.text_styles.iter_mut() {
            f.size = f.size.max(13.0) + 0.5;
        }
        s.spacing.item_spacing = vec2(8.0, 6.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.interact_size.y = 28.0;
        let v = &mut s.visuals;
        v.panel_fill = PANEL;
        v.window_fill = Color32::WHITE;
        v.override_text_color = Some(INK);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        v.widgets.inactive.weak_bg_fill = Color32::WHITE;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(0xC9, 0xD1, 0xDC));
        v.selection.bg_fill = Color32::from_rgb(0xCF, 0xE0, 0xFB);
        v.selection.stroke = Stroke::new(1.0, ACTION);
        for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.corner_radius = 8.into();
        }
    });
}

/// Gives a control a name that screen readers can say.
pub fn named(r: egui::Response, name: &str) -> egui::Response {
    r.ctx.accesskit_node_builder(r.id, |n| n.set_label(name));
    r
}

fn main_button(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).color(Color32::WHITE)).fill(ACTION)
}

fn table_name(t: &Table, d: Dialect) -> String {
    let usual = if d == Dialect::SqlServer { "dbo" } else { "public" };
    if t.schema.is_empty() || t.schema == usual { quote_ident(&t.name, d) } else { format!("{}.{}", quote_ident(&t.schema, d), quote_ident(&t.name, d)) }
}

/// Words outside quotes and comments, in capitals.
fn code_words(sql: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut c = sql.chars().peekable();
    while let Some(ch) = c.next() {
        match ch {
            '\'' | '"' | '[' => {
                let end = if ch == '[' { ']' } else { ch };
                for x in c.by_ref() {
                    if x == end {
                        break;
                    }
                }
                out.push(String::new());
            }
            '-' if c.peek() == Some(&'-') => {
                for x in c.by_ref() {
                    if x == '\n' {
                        break;
                    }
                }
                out.push(String::new());
            }
            _ if ch.is_alphanumeric() || ch == '_' => out.last_mut().unwrap().extend(ch.to_uppercase()),
            _ => out.push(String::new()),
        }
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Why this SQL deserves a question before it runs, if it does.
pub fn needs_confirming(sql: &str, safe: bool) -> Option<String> {
    const WRITES: [&str; 27] = [
        "INSERT", "UPDATE", "DELETE", "MERGE", "TRUNCATE", "DROP", "ALTER", "CREATE", "INTO", "GRANT", "REVOKE", "DENY", "EXEC", "EXECUTE", "CALL", "DO", "COPY", "RENAME", "REFRESH", "REINDEX",
        "VACUUM", "BULK", "DISABLE", "ENABLE", "COMMENT", "UPDATETEXT", "WRITETEXT",
    ];
    // These take effect even inside a transaction that is rolled back, or end that transaction.
    const ESCAPES: [&str; 13] = ["COMMIT", "ROLLBACK", "EXEC", "EXECUTE", "CALL", "DO", "BACKUP", "RESTORE", "SHUTDOWN", "KILL", "RECONFIGURE", "DBCC", "COPY"];
    let words = code_words(sql);
    let found = |list: &[&str]| {
        let mut v: Vec<&str> = list.iter().filter(|w| words.iter().any(|x| x == *w)).copied().collect();
        v.dedup();
        v.join(", ")
    };
    let escapes = found(&ESCAPES);
    if safe {
        return (!escapes.is_empty()).then(|| format!("Safe mode cannot promise to undo this, because it uses {escapes}."));
    }
    let writes = found(&WRITES);
    if writes.is_empty() && escapes.is_empty() {
        None
    } else {
        Some(format!("Safe mode is off, so the server keeps the changes. This uses {}.", if writes.is_empty() { escapes } else { writes }))
    }
}

/// Text of a .sql file. SQL Server's own tools often save UTF-16.
fn decode(b: &[u8]) -> String {
    let wide = |f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    let t = match b {
        [0xFF, 0xFE, ..] => wide(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => wide(u16::from_be_bytes),
        _ => String::from_utf8_lossy(b).trim_start_matches('\u{feff}').to_owned(),
    };
    t.replace("\r\n", "\n")
}

impl App {
    /// `real` is false in tests: nothing is read from or written to disk.
    pub fn new(ctx: &egui::Context, real: bool) -> Self {
        style(ctx);
        let save_to = std::env::var_os("APPDATA").or_else(|| std::env::var_os("HOME")).filter(|_| real).map(|d| PathBuf::from(d).join("sql-bubbles").join("last-session.json"));
        let saved: Option<Saved> = save_to.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok());
        let wake = ctx.clone();
        let mut app = Self {
            graph: Graph::default(),
            undo: Vec::new(),
            redo: Vec::new(),
            selected: None,
            editing: None,
            drag: Drag::None,
            view: View::default(),
            canvas_rect: Rect::NOTHING,
            fit_next: true,
            adder: None,
            dragged_in: None,
            problems: Vec::new(),
            map: Map::default(),
            main: Main::Build,
            plan: PlanView::default(),
            dialect: Dialect::SqlServer,
            sql: String::new(),
            drawn: None,
            typed: None,
            type_error: None,
            typing: false,
            look_at: None,
            palette_cat: 0,
            palette_search: String::new(),
            db: Db::start(move || wake.request_repaint()),
            config: Config::default(),
            status: Status::Offline,
            info: Info::default(),
            show_connect: false,
            connect_error: None,
            safe: true,
            running: false,
            outcome: None,
            result_tab: 0,
            note: None,
            confirm: None,
            save_to,
            saved: Moment::default(),
            last_save: Instant::now(),
        };
        app.map.open_cats.insert(4);
        match saved {
            Some(s) => {
                app.graph = s.graph;
                app.config = s.config;
                app.dialect = s.dialect.unwrap_or(Dialect::SqlServer);
                app.typed = s.typed;
            }
            None => {
                app.graph.outline(EXAMPLES[2].1);
            }
        }
        app.redraw_sql();
        app.saved = app.moment();
        app
    }

    pub fn dialect(&self) -> Dialect {
        self.dialect
    }

    fn moment(&self) -> Moment {
        (self.graph.clone(), self.typed.clone())
    }

    /// Writes the SQL again when the bubbles have changed.
    fn sync_sql(&mut self) {
        if self.drawn.as_ref().is_some_and(|(g, d)| *g == self.graph && *d == self.dialect) {
            return;
        }
        let old = std::mem::take(&mut self.sql);
        self.redraw_sql();
        // Moving a bubble a little keeps the typed text, with its comments and layout.
        if self.sql != old || self.type_error.is_some() {
            if self.typed.take().is_some_and(|t| t.contains("--") || t.contains("/*")) {
                self.say("The SQL was rewritten from the bubbles, without its comments. Undo brings them back.");
            }
            self.type_error = None;
        }
        self.typing = false;
    }

    fn redraw_sql(&mut self) {
        self.sql = self.graph.statements(self.dialect).join("\n;\n");
        self.problems = self.graph.problems(self.dialect);
        self.drawn = Some((self.graph.clone(), self.dialect));
        self.type_error = self.typed.as_ref().and_then(|t| parse::parse(t, self.dialect).err());
    }

    /// Draws bubbles for typed SQL. Text that is not finished yet leaves the bubbles alone.
    pub fn set_text(&mut self, ctx: &egui::Context, text: String) {
        if !self.typing {
            self.checkpoint();
            self.typing = true;
        }
        match parse::parse(&text, self.dialect) {
            Ok(p) => {
                let mut g = p.graph;
                if g.nodes.is_empty() {
                    g.outline("#START");
                }
                let changed = g.nodes.iter().zip(&self.graph.nodes).find(|(a, b)| a.1.word != b.1.word || a.1.alias != b.1.alias || a.1.style != b.1.style).map(|(a, _)| *a.0);
                self.look_at = changed.or_else(|| g.nodes.keys().nth(self.graph.nodes.len()).copied()).or(self.look_at.filter(|i| g.nodes.contains_key(i)));
                self.graph = g;
                (self.selected, self.editing) = (None, None);
                self.typed = Some(text);
                self.tidy_all(ctx);
                self.redraw_sql();
            }
            Err(e) => {
                self.typed = Some(text);
                self.type_error = Some(e);
            }
        }
    }

    #[cfg(test)]
    pub fn sql(&self) -> &str {
        &self.sql
    }

    pub fn say(&mut self, t: impl Into<String>) {
        self.note = Some((t.into(), false, Instant::now()));
    }
    pub fn say_error(&mut self, t: impl Into<String>) {
        self.note = Some((t.into(), true, Instant::now()));
    }

    /// Remembers the graph so the next change can be undone.
    pub fn checkpoint(&mut self) {
        self.typing = false;
        if self.undo.last().is_none_or(|(g, t)| *g != self.graph || *t != self.typed) {
            self.undo.push(self.moment());
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
    }

    fn step_history(&mut self, back: bool) {
        let now = self.moment();
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        while let Some(g) = from.pop() {
            if g != now {
                to.push(now);
                (self.graph, self.typed) = g;
                self.redraw_sql();
                self.typing = false;
                self.editing = None;
                self.selected = self.selected.filter(|s| self.graph.nodes.contains_key(s));
                break;
            }
        }
    }

    pub fn load_example(&mut self, ctx: &egui::Context, i: usize) {
        self.checkpoint();
        self.graph = Graph::default();
        self.graph.outline(EXAMPLES[i].1);
        self.selected = None;
        self.main = Main::Build;
        self.tidy_all(ctx);
    }

    /// Lines every tree up, one below the other.
    fn tidy_all(&mut self, ctx: &egui::Context) {
        let mut trees: Vec<(Id, Graph)> = self.graph.trees().into_iter().collect();
        trees.sort_by(|a, b| a.1.nodes[&a.0].y.total_cmp(&b.1.nodes[&b.0].y));
        let mut top = 0.0;
        for (root, mut g) in trees {
            g.tidy(root, &|n| width(ctx, n));
            let (left, high, low) = g.nodes.values().fold((f32::MAX, f32::MAX, f32::MIN), |(l, h, b), n| (l.min(n.x), h.min(n.y), b.max(n.y)));
            for (id, n) in g.nodes {
                let to = self.graph.nodes.get_mut(&id).unwrap();
                (to.x, to.y) = (n.x - left, n.y - high + top);
            }
            top += low - high + BUBBLE_H + 30.0;
        }
        self.fit_next = true;
    }

    /// Adds a map word to the canvas, under the selected bubble when there is one.
    pub fn put_on_canvas(&mut self, ctx: &egui::Context, item: usize) {
        self.main = Main::Build;
        self.add_node(ctx, Graph::word(&items()[item].name));
    }

    fn add_node(&mut self, ctx: &egui::Context, n: Node) {
        let parent = self.selected.filter(|s| self.graph.nodes.contains_key(s));
        let at = if self.canvas_rect.is_positive() { self.view.to_world(self.canvas_rect, self.canvas_rect.left_center() + vec2(60.0, 0.0)) } else { Pos2::ZERO };
        let typed = n.style == Style::Text && n.word.is_empty() || n.style == Style::Named;
        let id = self.insert(ctx, n, parent, at);
        if typed {
            self.editing = Some((id, true));
        } else if let Some(p) = parent
            && self.graph.nodes[&id].style == Style::Text
        {
            // Keep the parent selected so several columns can be added in a row.
            self.selected = Some(p);
        }
    }

    // ------------------------------------------------------------ server

    pub fn connect(&mut self) {
        self.connect_error = None;
        self.status = Status::Connecting;
        self.running = false;
        let _ = self.db.tx.send(Request::Connect(Box::new(self.config.clone())));
    }

    fn poll_server(&mut self, ctx: &egui::Context) {
        while let Ok(e) = self.db.rx.try_recv() {
            match e {
                Event::Connected(i) => {
                    self.status = Status::Online(i.version.clone());
                    self.config.database = i.database.clone();
                    if self.dialect != self.config.dialect() {
                        self.dialect = self.config.dialect();
                        // The same text can mean something else to another server.
                        if let Some(t) = self.typed.clone() {
                            self.set_text(ctx, t);
                        }
                    }
                    self.info = i;
                    self.show_connect = false;
                    self.say(format!("Connected. {} tables and views found.", self.info.tables.len()));
                }
                Event::ConnectFailed(e) => {
                    self.status = Status::Offline;
                    self.info = Info::default();
                    self.connect_error = Some(e);
                    self.show_connect = true;
                }
                Event::Ran(o) => {
                    self.running = false;
                    if o.error.is_none() && !o.undone {
                        let _ = self.db.tx.send(Request::Refresh);
                    }
                    self.result_tab = o.sets.len().saturating_sub(1);
                    self.outcome = Some(o);
                }
                Event::Planned(plans, out) => {
                    self.running = false;
                    self.plan.waiting = false;
                    self.plan.picked = None;
                    self.plan.actual = out.is_some();
                    self.plan.undone = out.as_ref().is_some_and(|o| o.undone);
                    self.plan.fit = true;
                    match plans {
                        Ok(p) => {
                            self.plan.error = p.is_empty().then(|| "there is no plan for this kind of statement. Try a SELECT.".into());
                            self.plan.plans = p;
                        }
                        Err(e) => {
                            self.plan.error = Some(e);
                            self.plan.plans.clear();
                        }
                    }
                    if let Some(o) = out {
                        if o.error.is_none() && !o.undone {
                            let _ = self.db.tx.send(Request::Refresh);
                        }
                        self.result_tab = o.sets.len().saturating_sub(1);
                        self.outcome = Some(o);
                    }
                }
                Event::Refreshed(i) => self.info = i,
            }
        }
    }

    /// The SQL to send, or `None` after saying why it cannot be sent yet.
    fn ready(&mut self, only: Option<Id>) -> Option<Vec<String>> {
        if let Some(e) = self.type_error.clone() {
            self.say_error(e);
            return None;
        }
        self.sync_sql();
        let list = match only {
            Some(id) => vec![self.graph.render(id, self.dialect)],
            None => self.graph.statements(self.dialect),
        };
        let batches = Graph::batches(list, self.dialect);
        if batches.iter().all(|b| b.trim().is_empty()) {
            self.say_error("Nothing to run. Type SQL, or connect bubbles to a START first.");
            return None;
        }
        if batches.iter().any(|b| b.contains(GAP)) {
            self.say_error("Some bubbles still need a branch. They have a red outline.");
            return None;
        }
        if !matches!(self.status, Status::Online(_)) {
            self.show_connect = true;
            return None;
        }
        (!self.running).then_some(batches)
    }

    /// Runs every START, or just the one given.
    pub fn run(&mut self, only: Option<Id>) {
        if let Some(batches) = self.ready(only) {
            self.ask_or_send(batches, false);
        }
    }

    /// Gets the execution plan. `measure` really runs the query, so the same questions apply.
    pub fn ask_plan(&mut self, measure: bool) {
        self.main = Main::Plan;
        let Some(batches) = self.ready(None) else { return };
        if measure {
            self.ask_or_send(batches, true);
        } else {
            self.wait_for_plan();
            let _ = self.db.tx.send(Request::Plan { batches, actual: false, safe: self.safe });
        }
    }

    fn wait_for_plan(&mut self) {
        self.running = true;
        self.plan.waiting = true;
        self.plan.error = None;
        self.plan.sql = self.sql.clone();
    }

    fn ask_or_send(&mut self, batches: Vec<String>, measure: bool) {
        match needs_confirming(&batches.join("\n;\n"), self.safe) {
            Some(why) => self.confirm = Some(Confirm { batches, measure, why }),
            None => self.send(batches, measure),
        }
    }

    fn send(&mut self, batches: Vec<String>, measure: bool) {
        self.running = true;
        let safe = self.safe;
        if measure {
            self.wait_for_plan();
        }
        let _ = self.db.tx.send(if measure {
            Request::Plan { batches, actual: true, safe }
        } else {
            Request::Run { batches, safe }
        });
    }

    // ------------------------------------------------------------ files

    fn save_session(&mut self, now: bool) {
        let Some(p) = &self.save_to else { return };
        if self.graph == self.saved.0 && self.typed == self.saved.1 && !now || !now && self.last_save.elapsed() < Duration::from_secs(2) {
            return;
        }
        let s = Saved { graph: self.graph.clone(), config: self.config.clone(), dialect: Some(self.dialect), typed: self.typed.clone() };
        let ok = p.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && serde_json::to_string(&s).is_ok_and(|t| std::fs::write(p, t).is_ok());
        self.last_save = Instant::now();
        self.saved = self.moment();
        if !ok && !now {
            self.say_error("Could not save your work automatically. Use File, Save bubbles.");
        }
    }

    fn save_file(&mut self, sql: bool) {
        let (name, ext) = if sql { ("query.sql", "sql") } else { ("query.bubbles.json", "json") };
        let Some(p) = rfd::FileDialog::new().set_file_name(name).add_filter(ext, &[ext]).save_file() else { return };
        let text = if sql { self.typed.clone().unwrap_or_else(|| self.sql.clone()) } else { serde_json::to_string_pretty(&self.graph).unwrap_or_default() };
        match std::fs::write(&p, text) {
            Ok(()) => self.say(format!("Saved {}", p.display())),
            Err(e) => self.say_error(format!("Could not save: {e}")),
        }
    }

    fn open_file(&mut self) {
        let Some(p) = rfd::FileDialog::new().add_filter("Bubbles", &["json"]).pick_file() else { return };
        match std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str::<Graph>(&t).map_err(|_| "this is not a bubbles file".into())) {
            Ok(g) if g.nodes.values().all(|n| n.cat < CATEGORIES.len() && n.parent.is_none_or(|p| g.nodes.contains_key(&p))) => {
                self.checkpoint();
                self.graph = g;
                self.selected = None;
                self.fit_next = true;
            }
            Ok(_) => self.say_error("Could not open: the file is damaged."),
            Err(e) => self.say_error(format!("Could not open: {e}.")),
        }
    }

    fn open_sql(&mut self, ctx: &egui::Context) {
        let Some(p) = rfd::FileDialog::new().add_filter("SQL", &["sql", "txt"]).pick_file() else { return };
        match std::fs::read(&p) {
            Ok(b) => {
                self.typing = false;
                self.main = Main::Build;
                self.set_text(ctx, decode(&b));
                self.typing = false;
            }
            Err(e) => self.say_error(format!("Could not open: {e}")),
        }
    }

    // ------------------------------------------------------------ suggestions

    /// Columns of the tables used in this statement, prefixed when there are several tables.
    fn columns_near(&self, id: Option<Id>) -> Vec<(String, String)> {
        let Some(id) = id else { return Vec::new() };
        let mut used: Vec<(&Table, String)> = Vec::new();
        for i in self.graph.subtree(self.graph.root(id)) {
            let n = &self.graph.nodes[&i];
            if n.style != Style::Text {
                continue;
            }
            if let Some(t) = self.info.tables.iter().find(|t| table_name(t, self.dialect).eq_ignore_ascii_case(&n.word) || format!("{}.{}", t.schema, t.name).eq_ignore_ascii_case(&n.word)) {
                let alias = self
                    .graph
                    .children(i)
                    .into_iter()
                    .find(|k| self.graph.nodes[k].word == "AS")
                    .and_then(|k| self.graph.children(k).first().map(|a| self.graph.nodes[a].word.clone()))
                    .or_else(|| Some(n.alias.clone()).filter(|a| !a.is_empty()))
                    .unwrap_or_else(|| quote_ident(&t.name, self.dialect));
                if !used.iter().any(|u| u.1 == alias) {
                    used.push((t, alias));
                }
            }
        }
        let many = used.len() > 1;
        used.iter()
            .flat_map(|(t, alias)| {
                t.columns.iter().map(move |(c, ty)| {
                    let c = quote_ident(c, self.dialect);
                    (if many { format!("{alias}.{c}") } else { c }, format!("{ty}, {}", t.name))
                })
            })
            .collect()
    }

    /// What usually comes next, then everything that matches the typed text.
    pub fn suggest(&self, parent: Option<Id>, query: &str) -> Vec<(Node, String)> {
        let q = query.trim().to_uppercase();
        let p = parent.and_then(|p| self.graph.nodes.get(&p));
        let word = p.map_or("", |n| n.word.as_str());
        let cat = p.map_or(0, |n| n.cat);
        let is_table = p.is_some_and(|n| n.style == Style::Text && self.info.tables.iter().any(|t| table_name(t, self.dialect) == n.word));
        let ms = self.dialect == Dialect::SqlServer;
        let next: &str = match (p.map(|n| n.style), word) {
            (None, _) => "#START;SELECT;FROM;WHERE;GROUP BY;ORDER BY;#SUBQUERY",
            (Some(Style::Start | Style::Query | Style::Named), _) if ms => "SELECT;FROM;WHERE;LEFT JOIN;INNER JOIN;GROUP BY;HAVING;ORDER BY;WITH;UNION ALL;INSERT INTO;VALUES;UPDATE;SET;DELETE FROM;CREATE TABLE",
            (Some(Style::Start | Style::Query | Style::Named), _) => "SELECT;FROM;WHERE;LEFT JOIN;INNER JOIN;GROUP BY;HAVING;ORDER BY;LIMIT;WITH;UNION ALL;INSERT INTO;VALUES;UPDATE;SET;DELETE FROM;CREATE TABLE",
            (_, "SELECT") => "*;TOP;DISTINCT;COUNT;SUM;AVG;MAX;MIN;ROW_NUMBER;CASE;COALESCE",
            (_, "FROM" | "INTO" | "UPDATE" | "INSERT INTO" | "DELETE FROM") => "#SUBQUERY;( , )",
            (_, w) if w.ends_with("JOIN") => "ON;#SUBQUERY",
            (_, "WHERE" | "HAVING" | "ON" | "AND" | "OR" | "NOT" | "WHEN" | "CHECK" | "FILTER" | "IF" | "WHILE") => "=;>;<;>=;<=;<>;LIKE;IN;BETWEEN;IS NULL;IS NOT NULL;AND;OR;NOT;EXISTS",
            (_, "OVER") => "PARTITION BY;ORDER BY;ROWS BETWEEN",
            (_, w) if w.ends_with("BETWEEN") && cat == 4 => "UNBOUNDED PRECEDING;CURRENT ROW;UNBOUNDED FOLLOWING;PRECEDING;FOLLOWING",
            (_, "CASE") => "WHEN;ELSE",
            (_, "IN" | "NOT IN" | "EXISTS" | "NOT EXISTS" | "ANY" | "=" | ">" | "<") => "#SUBQUERY",
            (_, "CAST" | "TRY_CAST") => "INT;VARCHAR;DATE;DECIMAL;FLOAT",
            (_, "CREATE VIEW") => "AS",
            (_, "AS") => "#SUBQUERY",
            (_, "CREATE TABLE") => "( , )",
            (_, "SET") => "=",
            (_, "WITHIN GROUP") => "ORDER BY",
            _ if is_table => "AS",
            (Some(Style::Text), _) => "DESC;ASC;AS;INT;VARCHAR;DATE;NOT NULL;PRIMARY KEY",
            _ if cat == 4 => "OVER",
            _ if cat == 3 => "OVER;DISTINCT;AS",
            _ => "AS;OVER",
        };
        let mut out: Vec<(Node, String)> = Vec::new();
        let wants_table = matches!(word, "FROM" | "UPDATE" | "INSERT INTO" | "DELETE FROM" | "TRUNCATE TABLE" | "DROP TABLE") || word.ends_with("JOIN");
        let hit = |s: &str| q.is_empty() || s.to_uppercase().contains(&q);
        if wants_table {
            for t in self.info.tables.iter().filter(|t| hit(&t.name) || hit(&t.schema)).take(40) {
                out.push((Graph::text(table_name(t, self.dialect)), if t.is_view { "view".into() } else { "table".into() }));
            }
        }
        let clause = p.is_none_or(|n| matches!(n.style, Style::Start | Style::Query | Style::Named));
        let columns = if wants_table || clause || is_table { Vec::new() } else { self.columns_near(parent) };
        let words = next.split(';').filter(|w| hit(w.trim_start_matches('#'))).map(|w| {
            let desc = catalogue::find(w).map(|i| items()[i].desc.clone()).unwrap_or_default();
            let desc = match w {
                "#START" => "Begins a statement. Only bubbles connected to a START run.".into(),
                "#SUBQUERY" => "A query inside a query.".into(),
                "*" => "Every column.".into(),
                _ => desc,
            };
            (Graph::word(w), desc)
        });
        let columns = columns.into_iter().filter(|c| hit(&c.0)).map(|(c, t)| (Graph::text(c), t));
        // Tests come before columns under WHERE; columns come first elsewhere.
        if matches!(word, "WHERE" | "HAVING" | "ON" | "AND" | "OR" | "OVER" | "CASE") || cat == 4 && word != "OVER" && q.is_empty() && !matches!(p.map(|n| n.style), Some(Style::Func)) {
            out.extend(words);
            out.extend(columns);
        } else {
            out.extend(columns);
            out.extend(words);
        }
        if word == "WITH" || word == "WITH RECURSIVE" {
            out.insert(0, (Node { style: Style::Named, cat: 0, ..Graph::text(if query.trim().is_empty() { "MyQuery" } else { query.trim() }) }, "Names a temporary result you can use below.".into()));
        }
        if !q.is_empty() {
            let bit = self.dialect.bit();
            let mut found: Vec<(u8, usize)> = items()
                .iter()
                .enumerate()
                .filter(|(_, it)| it.dialects & bit != 0 && it.name.to_uppercase().contains(&q))
                .map(|(i, it)| {
                    let n = it.name.to_uppercase();
                    (if n == q { 0 } else if n.starts_with(&q) && it.everyday { 1 } else if n.starts_with(&q) { 2 } else if it.everyday { 3 } else { 4 }, i)
                })
                .collect();
            found.sort();
            let exact = found.first().is_some_and(|f| f.0 == 0);
            for (_, i) in found.into_iter().take(60) {
                let it = &items()[i];
                if !out.iter().any(|(n, _)| n.word == it.name) {
                    let n = Graph::word(&it.name);
                    out.push((n, it.desc.clone()));
                }
            }
            // Whatever was typed can always be used as it is.
            let typed = (Graph::text(query.trim()), "Use exactly what you typed.".to_owned());
            let has_exact = exact || out.iter().any(|(n, _)| n.word.to_uppercase() == q);
            if exact {
                // An exact word wins over partial matches.
                if let Some(k) = out.iter().position(|(n, _)| n.word.to_uppercase() == q) {
                    let e = out.remove(k);
                    out.insert(0, e);
                }
            }
            let value = query.trim().starts_with(|c: char| c.is_ascii_digit() || c == '\'' || c == '@') || query.contains('.');
            out.insert(if value || (out.is_empty() && !has_exact) { 0 } else { 1 }, typed);
        } else {
            out.push((Graph::text(""), "Type a column, number or 'text'.".into()));
        }
        out
    }

    fn adder_ui(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.adder.take() else { return };
        let list = self.suggest(a.parent, &a.query);
        a.index = a.index.min(list.len().saturating_sub(1));
        let mut chosen = None;
        let (up, down, enter, esc) = ctx.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            (i.consume_key(none, Key::ArrowUp), i.consume_key(none, Key::ArrowDown), i.consume_key(none, Key::Enter), i.consume_key(none, Key::Escape))
        });
        if up {
            a.index = a.index.saturating_sub(1);
        }
        if down {
            a.index = (a.index + 1).min(list.len().saturating_sub(1));
        }
        if enter {
            chosen = Some(a.index);
        }
        let screen = ctx.content_rect();
        // The list asks for its full height; otherwise it stays as small as its shortest search.
        let tall = (list.len() as f32 * 36.0).min(420.0).min(screen.height() - 90.0);
        let at = pos2(a.at.x.min(screen.right() - 460.0).max(8.0), a.at.y.min(screen.bottom() - 500.0).max(8.0));
        let r = egui::Area::new(egui::Id::unique("adder")).order(egui::Order::Foreground).fixed_pos(at).show(ctx, |ui| {
            Frame::popup(ui.style()).inner_margin(10).show(ui, |ui| {
                ui.set_width(430.0);
                let hint = match a.parent.and_then(|p| self.graph.nodes.get(&p)) {
                    Some(n) => format!("What goes under {}?", label(n)),
                    None => "Which bubble?".into(),
                };
                let e = named(ui.add(TextEdit::singleline(&mut a.query).hint_text(hint).desired_width(f32::INFINITY)), "Search for a bubble to add");
                if a.focus {
                    e.request_focus();
                    a.focus = false;
                }
                if e.changed() {
                    a.index = 0;
                }
                ScrollArea::vertical().max_height(tall).min_scrolled_height(tall).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (k, (n, hint)) in list.iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label(n)));
                        if (up || down) && a.index == k {
                            resp.scroll_to_me(None);
                        }
                        if a.index == k || resp.hovered() {
                            ui.painter().rect_filled(r, 8.0, Color32::from_rgb(0xE8, 0xEF, 0xFB));
                        }
                        let w = text_width(ui.ctx(), &label(n), 13.0) + 24.0;
                        let b = Rect::from_min_size(r.min + vec2(4.0, 3.0), vec2(w.max(34.0), 24.0));
                        paint_bubble(ui.painter(), b, fill_of(n), &label(n), 13.0, false, None);
                        let room = Rect::from_min_max(pos2(b.right() + 8.0, r.top()), r.right_bottom());
                        ui.painter().with_clip_rect(room).text(room.left_center(), egui::Align2::LEFT_CENTER, hint, FontId::proportional(12.0), MUTED);
                        if resp.clicked() {
                            chosen = Some(k);
                        }
                    }
                });
            });
        });
        if let Some((n, _)) = chosen.and_then(|k| list.get(k)).cloned() {
            let typed = n.style == Style::Text && n.word.is_empty();
            let id = self.insert(ctx, n, a.parent, a.world);
            if typed {
                self.editing = Some((id, true));
            }
            return;
        }
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !r.response.rect.contains(p)));
        if !esc && !outside {
            self.adder = Some(a);
        }
    }

    // ------------------------------------------------------------ panels

    fn top_bar(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("SQL Bubbles").size(18.0));
            ui.add_space(6.0);
            ui.selectable_value(&mut self.main, Main::Build, "Build");
            ui.selectable_value(&mut self.main, Main::Plan, "Execution plan");
            ui.selectable_value(&mut self.main, Main::Map, "Keyword map");
            ui.separator();
            ui.menu_button("File", |ui| {
                if ui.button("New").clicked() {
                    self.checkpoint();
                    self.graph = Graph::default();
                    self.graph.outline("#START");
                    self.fit_next = true;
                    ui.close();
                }
                if ui.button("Open bubbles…").clicked() {
                    ui.close();
                    self.open_file();
                }
                if ui.button("Open .sql…").clicked() {
                    ui.close();
                    self.open_sql(ui.ctx());
                }
                if ui.button("Save bubbles…").clicked() {
                    ui.close();
                    self.save_file(false);
                }
                if ui.button("Save as .sql…").clicked() {
                    ui.close();
                    self.save_file(true);
                }
            });
            ui.menu_button("Examples", |ui| {
                ui.colored_label(MUTED, "These use the SalesDB course database");
                for (i, e) in EXAMPLES.iter().enumerate() {
                    if ui.button(e.0).clicked() {
                        self.load_example(ui.ctx(), i);
                        ui.close();
                    }
                }
            });
            if ui.add_enabled(!self.undo.is_empty(), Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                self.step_history(true);
            }
            if ui.add_enabled(!self.redo.is_empty(), Button::new("Redo")).on_hover_text("Ctrl+Y").clicked() {
                self.step_history(false);
            }
            if ui.button("Tidy up").on_hover_text("Line everything up and show it all").clicked() {
                self.checkpoint();
                self.tidy_all(ui.ctx());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if self.running { "Running…" } else { "Run" };
                if ui.add_enabled(!self.running, main_button(label).min_size(vec2(84.0, 30.0))).on_hover_text("F5 or Ctrl+Enter").clicked() {
                    self.run(None);
                }
                ui.checkbox(&mut self.safe, "Safe mode").on_hover_text("Changes run on the server and are then undone, so you can practise INSERT, UPDATE and DELETE without keeping anything.");
                ui.separator();
                match self.status.clone() {
                    Status::Online(v) => {
                        if ui.button("Server…").on_hover_text(v).clicked() {
                            self.show_connect = true;
                        }
                        if !self.info.databases.is_empty() {
                            let mut pick = self.info.database.clone();
                            let r = ComboBox::from_id_salt("database").width(150.0).selected_text(pick.clone()).show_ui(ui, |ui| {
                                for d in &self.info.databases {
                                    ui.selectable_value(&mut pick, d.clone(), d);
                                }
                            });
                            named(r.response, "Database");
                            if pick != self.info.database && !self.running {
                                self.config.database = pick;
                                self.connect();
                            }
                        }
                        let (r, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, Color32::from_rgb(0x12, 0xB8, 0x86));
                        ui.colored_label(GOOD, "Connected");
                    }
                    Status::Connecting => {
                        ui.spinner();
                        ui.label("Connecting…");
                    }
                    Status::Offline => {
                        if ui.button("Connect to a server").clicked() {
                            self.show_connect = true;
                        }
                        let r = ComboBox::from_id_salt("dialect").width(110.0).selected_text(self.dialect.name()).show_ui(ui, |ui| {
                            for d in [Dialect::SqlServer, Dialect::Postgres] {
                                ui.selectable_value(&mut self.dialect, d, d.name());
                            }
                        });
                        named(r.response, "SQL dialect");
                    }
                }
            });
        });
    }

    /// The Scratch-style word list: categories on the left, bubbles on the right.
    fn palette(&mut self, ui: &mut Ui) {
        named(ui.add(TextEdit::singleline(&mut self.palette_search).hint_text("Find a word").desired_width(f32::INFINITY)), "Find a word");
        ui.horizontal_wrapped(|ui| {
            for (name, node) in [("START", Graph::word("#START")), ("Value", Graph::text("")), ("Subquery", Graph::word("#SUBQUERY")), ("Name", Node { style: Style::Named, cat: 0, ..Graph::text("MyQuery") })] {
                let r = self.palette_bubble(ui, &node, name, "");
                if r.clicked() {
                    self.add_node(ui.ctx(), node);
                }
            }
        });
        ui.separator();
        let q = self.palette_search.trim().to_uppercase();
        ui.horizontal_top(|ui| {
            if q.is_empty() {
                ScrollArea::vertical().id_salt("cats").show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.set_width(74.0);
                        for c in std::iter::once(YOUR_DATA).chain(0..YOUR_DATA) {
                            let (r, resp) = ui.allocate_exact_size(vec2(74.0, 47.0), Sense::click());
                            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, CATEGORIES[c].name));
                            if self.palette_cat == c {
                                ui.painter().rect_filled(r, 8.0, Color32::from_rgb(0xDF, 0xE8, 0xF7));
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, 8.0, Color32::from_rgb(0xEA, 0xEE, 0xF4));
                            }
                            ui.painter().circle(pos2(r.center().x, r.top() + 12.0), 7.5, color(c), Stroke::new(1.0, darken(color(c), 0.78)));
                            let g = ui.painter().layout_job(LayoutJob {
                                halign: Align::Center,
                                wrap: egui::text::TextWrapping { max_width: 72.0, ..Default::default() },
                                ..LayoutJob::simple(CATEGORIES[c].name.into(), FontId::proportional(10.5), INK, 72.0)
                            });
                            ui.painter().galley(pos2(r.center().x, r.top() + 21.0), g, INK);
                            if resp.clicked() {
                                self.palette_cat = c;
                            }
                        }
                    });
                });
            }
            ui.vertical(|ui| {
                // One row per heading or word, drawn only when visible: some categories are huge.
                enum Row {
                    Head(String),
                    Word(Node, String, bool),
                }
                let mut rows: Vec<Row> = Vec::new();
                let bit = self.dialect.bit();
                if self.palette_cat == YOUR_DATA || !q.is_empty() {
                    for t in &self.info.tables {
                        let in_table = q.is_empty() || t.name.to_uppercase().contains(&q);
                        let cols: Vec<_> = t.columns.iter().filter(|c| in_table || c.0.to_uppercase().contains(&q)).collect();
                        if in_table || !cols.is_empty() {
                            rows.push(Row::Word(Graph::text(table_name(t, self.dialect)), format!("{} with {} columns", if t.is_view { "View" } else { "Table" }, t.columns.len()), false));
                            for (c, ty) in cols {
                                rows.push(Row::Word(Graph::text(quote_ident(c, self.dialect)), ty.clone(), true));
                            }
                        }
                    }
                }
                let mut group = "";
                for it in items().iter().filter(|it| it.dialects & bit != 0 && if q.is_empty() { it.cat == self.palette_cat } else { it.name.to_uppercase().contains(&q) }) {
                    if it.group != group {
                        rows.push(Row::Head(if q.is_empty() { it.group.clone() } else { format!("{}: {}", CATEGORIES[it.cat].name, it.group) }));
                        group = &it.group;
                    }
                    // Built from the item itself, because a few names exist twice (LEFT, UPDATE).
                    rows.push(Row::Word(Node { style: it.style, cat: it.cat, ..Graph::text(it.name.clone()) }, it.desc.clone(), false));
                }
                if self.info.tables.is_empty() && self.palette_cat == YOUR_DATA && q.is_empty() {
                    ui.label("Your tables and columns appear here.");
                    if ui.button("Connect to a server").clicked() {
                        self.show_connect = true;
                    }
                }
                if rows.is_empty() {
                    ui.label(format!("No {} word contains \"{}\".", self.dialect.name(), self.palette_search.trim()));
                }
                ScrollArea::vertical().id_salt(("words", self.palette_cat, q.is_empty())).auto_shrink(false).show_rows(ui, 28.0, rows.len(), |ui, range| {
                    for r in &rows[range] {
                        match r {
                            Row::Head(t) => {
                                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Max), |ui| {
                                    ui.set_min_height(28.0);
                                    ui.add(egui::Label::new(RichText::new(t).color(MUTED).size(12.5)).truncate());
                                });
                            }
                            Row::Word(n, hint, nested) => {
                                ui.allocate_ui_with_layout(vec2(ui.available_width(), 28.0), Layout::left_to_right(Align::Center), |ui| {
                                    ui.set_min_height(28.0);
                                    if *nested {
                                        ui.add_space(14.0);
                                    }
                                    if self.palette_bubble(ui, n, &label(n), hint).clicked() {
                                        self.add_node(ui.ctx(), n.clone());
                                    }
                                });
                            }
                        }
                    }
                });
            });
        });
    }

    fn palette_bubble(&mut self, ui: &mut Ui, n: &Node, text: &str, hint: &str) -> egui::Response {
        let w = (text_width(ui.ctx(), text, 13.5) + 24.0).max(36.0);
        let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click_and_drag());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, text));
        let ring = resp.hovered().then(|| Stroke::new(2.0, INK));
        paint_bubble(ui.painter(), r, fill_of(n), text, 13.5, false, ring);
        if resp.drag_started() {
            self.main = Main::Build;
            self.dragged_in = Some(n.clone());
        }
        if hint.is_empty() { resp } else { resp.on_hover_text(hint) }
    }

    fn details(&mut self, ui: &mut Ui) {
        if self.main == Main::Plan {
            return self.plan_details(ui);
        }
        if self.main == Main::Map {
            match self.map.picked {
                Some(i) => {
                    let it = &items()[i];
                    ui.label(RichText::new(&it.name).size(19.0));
                    ui.colored_label(MUTED, format!("{}: {}", CATEGORIES[it.cat].name, it.group));
                    let known: Vec<&str> = [(1, "SQL Server"), (2, "PostgreSQL"), (4, "SQL standard")].iter().filter(|(b, _)| it.dialects & b != 0).map(|x| x.1).collect();
                    ui.colored_label(MUTED, format!("Known by {}", known.join(", ")));
                    if ui.add(main_button("Put on the canvas")).clicked() {
                        self.put_on_canvas(ui.ctx(), i);
                    }
                    word_help(ui, it);
                }
                None => {
                    ui.label(RichText::new("Keyword map").size(17.0));
                    ui.label("Click a box to open or close it. Click a word to see what it does. Double-click a word to use it.");
                    ui.label("Scroll to zoom, drag to move around.");
                }
            }
            return;
        }
        let Some(id) = self.selected.filter(|i| self.graph.nodes.contains_key(i)) else {
            ui.label(RichText::new("How it works").size(17.0));
            for t in [
                "Every bubble is one piece of SQL. Pull a wire from the round + on its right side to connect the next one.",
                "Branches are read from top to bottom. Drag a bubble up or down to change the order.",
                "Only bubbles connected to a START run. Loose bubbles look faded.",
                "Drop a bubble on another one to connect it. Drag it far away, or click the middle of a wire, to disconnect it.",
                "You can also type or paste SQL in the box below. The bubbles follow as you type.",
                "Double-click a value to type. Double-click empty space to add a bubble.",
            ] {
                ui.label(t);
                ui.add_space(2.0);
            }
            return;
        };
        let before = self.graph.nodes[&id].clone();
        let kids = self.graph.children(id).len();
        let mut n = before.clone();
        ui.label(RichText::new(label(&Node { alias: String::new(), ..n.clone() })).size(19.0));
        for (_, p) in self.problems.iter().filter(|p| p.0 == id) {
            ui.colored_label(BAD, p);
        }
        if matches!(n.style, Style::Text | Style::Named) {
            ui.label(if n.style == Style::Text { "Text in the query" } else { "Name of this result" });
            named(ui.add(TextEdit::singleline(&mut n.word).desired_width(f32::INFINITY)), "Text of this bubble");
            if n.style == Style::Text {
                ui.colored_label(MUTED, "Put 'single quotes' around text. Columns and numbers need none.");
            }
        }
        if matches!(n.style, Style::Text | Style::Func | Style::FuncAs | Style::FuncFrom | Style::Infix | Style::Wrap | Style::Query) {
            ui.label("Rename it in the result (AS)");
            named(ui.add(TextEdit::singleline(&mut n.alias).desired_width(f32::INFINITY).hint_text("optional")), "Rename it in the result");
        }
        if !matches!(n.style, Style::Text | Style::Named | Style::Start | Style::Query) {
            ui.label("How it joins its branches");
            let now = Style::PICKABLE.iter().find(|s| s.0 == n.style).map_or("Built in for this word", |s| s.1);
            let r = ComboBox::from_id_salt("style").width(200.0).selected_text(now).show_ui(ui, |ui| {
                for (s, t) in Style::PICKABLE {
                    ui.selectable_value(&mut n.style, s, t);
                }
            });
            named(r.response, "How it joins its branches");
        }
        if n != before {
            // Typing makes one undo step per bubble, not one per letter.
            let typing = self.undo.last().is_some_and(|(g, _)| g.nodes.len() == self.graph.nodes.len() && g.nodes.iter().all(|(i, x)| *i == id || Some(x) == self.graph.nodes.get(i)));
            if !typing {
                self.checkpoint();
            }
            self.graph.nodes.insert(id, n.clone());
            self.tidy(ui.ctx(), id);
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add a branch").on_hover_text("Tab").clicked() {
                let p = ui.min_rect().left_bottom() - vec2(60.0, 0.0);
                self.adder = Some(Adder::new(p, Some(id), Pos2::ZERO));
            }
            if ui.button("Duplicate").on_hover_text("Ctrl+D").clicked() {
                self.duplicate(ui.ctx(), id);
            }
            if ui.button("Delete").on_hover_text("Delete. Branches stay and move up.").clicked() {
                self.delete(ui.ctx(), id, false);
            }
            if kids > 0 && ui.button("Delete with branches").clicked() {
                self.delete(ui.ctx(), id, true);
            }
        });
        if n.style != Style::Text
            && let Some(it) = items().iter().find(|it| it.name == n.word && it.cat == n.cat)
        {
            word_help(ui, it);
        }
    }

    fn sql_pane(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Your SQL").size(15.0));
            if ui.button("Copy").clicked() {
                ui.ctx().copy_text(self.typed.clone().unwrap_or_else(|| self.sql.clone()));
                self.say("SQL copied.");
            }
            let messy = self.type_error.is_none() && self.typed.as_ref().is_some_and(|t| *t != self.sql);
            if ui.add_enabled(messy, Button::new("Format")).on_hover_text("Write it neatly from the bubbles. Comments are dropped.").clicked() {
                self.checkpoint();
                self.typed = None;
            }
            let problem = match (&self.type_error, self.problems.first()) {
                (Some(e), _) => Some((None, e.clone())),
                (None, Some((id, p))) => {
                    let more = if self.problems.len() > 1 { format!(" (+{} more)", self.problems.len() - 1) } else { String::new() };
                    Some((Some(*id), format!("{p}{more}")))
                }
                _ => None,
            };
            match problem {
                Some((id, t)) => {
                    let r = ui.add(egui::Label::new(RichText::new(t).color(BAD)).truncate().sense(Sense::click()));
                    if id.is_some() && r.on_hover_text("Click to select that bubble").clicked() {
                        self.selected = id;
                        self.main = Main::Build;
                    }
                }
                None => {
                    ui.add(egui::Label::new(RichText::new("Type or paste, bubbles follow").color(MUTED)).truncate());
                }
            }
        });
        let mut layout = |ui: &Ui, t: &dyn egui::TextBuffer, w: f32| {
            let mut j = highlight(t.as_str());
            j.wrap.max_width = w;
            ui.fonts_mut(|f| f.layout_job(j))
        };
        ScrollArea::both().id_salt("sql").auto_shrink(false).show(ui, |ui| {
            let mut text = self.typed.clone().unwrap_or_else(|| self.sql.clone());
            let rows = (ui.available_height() / 18.0) as usize;
            let edit = TextEdit::multiline(&mut text).frame(Frame::NONE).code_editor().hint_text("Type or paste SQL here").desired_rows(rows).desired_width(f32::INFINITY).layouter(&mut layout);
            let r = named(ui.add(edit), "Your SQL");
            if r.changed() {
                self.set_text(ui.ctx(), text);
            }
            if r.lost_focus() {
                self.typing = false;
            }
        });
    }

    fn results_pane(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Results").size(15.0));
            if self.running {
                ui.spinner();
                ui.label("Running on the server…");
            } else if let Some(o) = &self.outcome {
                if o.sets.len() > 1 {
                    for i in 0..o.sets.len() {
                        ui.selectable_value(&mut self.result_tab, i, format!("Result {}", i + 1));
                    }
                }
                if let Some(s) = o.sets.get(self.result_tab) {
                    let n = s.rows.len();
                    ui.colored_label(MUTED, if s.more { format!("First {n} rows") } else { format!("{n} row{}", if n == 1 { "" } else { "s" }) });
                }
                ui.colored_label(MUTED, format!("{} ms", o.elapsed.as_millis()));
            }
        });
        let Some(o) = self.outcome.as_ref() else {
            ui.colored_label(MUTED, "Press Run to send the query to your server.");
            return;
        };
        if let Some(e) = &o.error {
            ScrollArea::vertical().id_salt("err").max_height(90.0).show(ui, |ui| ui.add(egui::Label::new(RichText::new(format!("The server said: {e}")).color(BAD)).wrap()));
        }
        for m in o.messages.iter().take(6) {
            ui.label(m);
        }
        if o.undone && o.messages.iter().any(|m| m.ends_with("affected.")) {
            ui.colored_label(GOOD, "Safe mode is on, so these changes were undone. Turn it off to keep them.");
        }
        let Some(s) = o.sets.get(self.result_tab) else {
            if o.error.is_none() && o.messages.is_empty() {
                ui.label("Done. The server returned no rows.");
            }
            return;
        };
        let tab = self.result_tab;
        ScrollArea::horizontal().id_salt(("grid", tab)).auto_shrink(false).show(ui, |ui| {
            let cell = |ui: &mut Ui, t: RichText| {
                ui.add(egui::Label::new(t).truncate());
            };
            egui_extras::TableBuilder::new(ui)
                .id_salt((tab, &s.columns))
                .striped(true)
                .auto_shrink(false)
                .column(egui_extras::Column::exact(40.0))
                .columns(egui_extras::Column::initial(130.0).at_least(50.0).resizable(true).clip(true), s.columns.len())
                .header(24.0, |mut h| {
                    h.col(|_| {});
                    for c in &s.columns {
                        h.col(|ui| cell(ui, RichText::new(if c.is_empty() { "(no name)" } else { c }).color(ACTION)));
                    }
                })
                .body(|b| {
                    b.rows(22.0, s.rows.len(), |mut row| {
                        let i = row.index();
                        row.col(|ui| cell(ui, RichText::new((i + 1).to_string()).color(MUTED)));
                        for v in &s.rows[i] {
                            row.col(|ui| match v {
                                Some(t) => {
                                    // One line per cell; very long values are cut for display only.
                                    let line: String = t.chars().take(300).map(|c| if c.is_control() { ' ' } else { c }).collect();
                                    cell(ui, RichText::new(line));
                                }
                                None => cell(ui, RichText::new("NULL").italics().color(MUTED)),
                            });
                        }
                    });
                });
        });
    }

    fn connect_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_connect {
            return;
        }
        let mut open = true;
        let mut go = false;
        egui::Window::new("Connect to a server").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, vec2(0.0, -40.0)).show(ctx, |ui| {
            ui.set_width(420.0);
            let c = &mut self.config;
            let was = c.kind;
            ui.horizontal(|ui| {
                ui.selectable_value(&mut c.kind, Kind::SqlServer, "SQL Server");
                ui.selectable_value(&mut c.kind, Kind::Postgres, "PostgreSQL");
                ui.selectable_value(&mut c.kind, Kind::Odbc, "Other (ODBC)");
            });
            if was != c.kind {
                c.server = if c.kind == Kind::Postgres { "localhost:5432".into() } else { r".\SQLEXPRESS".into() };
                (c.database, c.user, c.password) = Default::default();
                self.connect_error = None;
            }
            ui.add_space(6.0);
            let field = |ui: &mut Ui, name: &str, v: &mut String, hint: &str, secret: bool| {
                ui.label(name);
                named(ui.add(TextEdit::singleline(v).hint_text(hint).password(secret).desired_width(f32::INFINITY)), name);
            };
            if c.kind == Kind::Odbc {
                field(ui, "ODBC connection string", &mut c.odbc, "Driver={MySQL ODBC 9.0 Unicode Driver};Server=…;", true);
                ui.colored_label(MUTED, "Works with any database that has an ODBC driver on this computer. It is not saved, because it may hold a password.");
            } else {
                field(ui, "Server", &mut c.server, "", false);
                field(ui, "Database", &mut c.database, "Leave empty for the default", false);
                if c.kind == Kind::SqlServer {
                    ui.checkbox(&mut c.windows_login, "Log in with my Windows account");
                }
                if c.kind == Kind::Postgres || !c.windows_login {
                    field(ui, "User", &mut c.user, if c.kind == Kind::Postgres { "postgres" } else { "" }, false);
                    field(ui, "Password", &mut c.password, "", true);
                    ui.colored_label(MUTED, "The password is kept in memory only and never saved.");
                }
                ui.checkbox(&mut c.trust_cert, "Trust this server without checking its certificate")
                    .on_hover_text("Needed for most servers on your own computer. Turn it off for servers on the internet.");
            }
            if let Some(e) = &self.connect_error {
                ui.add_space(4.0);
                ui.add(egui::Label::new(RichText::new(format!("Could not connect: {e}")).color(BAD)).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let busy = self.status == Status::Connecting;
                if ui.add_enabled(!busy, main_button(if busy { "Connecting…" } else { "Connect" })).clicked() || !busy && ui.input(|i| i.key_pressed(Key::Enter)) {
                    go = true;
                }
                if matches!(self.status, Status::Online(_)) && ui.button("Disconnect").clicked() {
                    let _ = self.db.tx.send(Request::Disconnect);
                    self.status = Status::Offline;
                    self.info = Info::default();
                    self.show_connect = false;
                }
            });
        });
        if go {
            self.connect();
        }
        if !open {
            self.show_connect = false;
        }
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some(c) = self.confirm.take() else { return };
        let mut keep = true;
        let r = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.label(RichText::new("Run this on the server?").size(17.0));
            ui.label(&c.why);
            ui.colored_label(MUTED, format!("Server {}, database {}", if self.config.kind == Kind::Odbc { "over ODBC" } else { &self.config.server }, self.info.database));
            ScrollArea::vertical().max_height(260.0).min_scrolled_height(260.0).show(ui, |ui| {
                Frame::new().fill(PANEL).inner_margin(8).corner_radius(8).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(highlight(&c.batches.join("\n;\n")));
                });
            });
            ui.horizontal(|ui| {
                if ui.add(Button::new(RichText::new("Run it").color(Color32::WHITE)).fill(BAD)).clicked() {
                    self.send(c.batches.clone(), c.measure);
                    keep = false;
                }
                if ui.button("Cancel").clicked() {
                    keep = false;
                }
            });
        });
        if keep && !r.should_close() {
            self.confirm = Some(c);
        }
    }

    fn note_ui(&mut self, ctx: &egui::Context) {
        let Some((text, bad, at)) = self.note.clone() else { return };
        let left = Duration::from_secs(if bad { 6 } else { 3 }).saturating_sub(at.elapsed());
        if left.is_zero() {
            self.note = None;
            return;
        }
        ctx.request_repaint_after(left);
        egui::Area::new(egui::Id::unique("note")).order(egui::Order::Tooltip).anchor(egui::Align2::CENTER_TOP, vec2(0.0, 58.0)).interactable(false).show(ctx, |ui| {
            Frame::new().fill(if bad { BAD } else { INK }).corner_radius(10).inner_margin(Margin::symmetric(14, 8)).show(ui, |ui| ui.colored_label(Color32::WHITE, text));
        });
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let run = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F5) || i.consume_key(egui::Modifiers::COMMAND, Key::Enter));
        if run && self.confirm.is_none() {
            self.run(None);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::L)) && self.confirm.is_none() {
            self.ask_plan(false);
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, Key::Z) || i.consume_key(egui::Modifiers::COMMAND, Key::Y)) {
                self.step_history(false);
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::Z)) {
                self.step_history(true);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll_server(&ctx);
        self.shortcuts(&ctx);
        // The first frame has no layout yet for the starting example.
        if self.fit_next && self.graph.nodes.values().all(|n| n.x == 0.0) {
            self.tidy_all(&ctx);
        }
        self.sync_sql();

        let bar = |fill| Frame::new().fill(fill).inner_margin(Margin::symmetric(12, 8));
        Panel::top("top").frame(bar(Color32::WHITE)).show(ui, |ui| self.top_bar(ui));
        if self.main != Main::Plan {
            Panel::left("words").frame(bar(PANEL)).default_size(310.0).size_range(240.0..=460.0).show(ui, |ui| self.palette(ui));
        }
        Panel::right("details").frame(bar(PANEL)).default_size(270.0).size_range(220.0..=420.0).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.details(ui));
        });
        if self.main != Main::Map {
            Panel::bottom("output").frame(bar(Color32::WHITE)).default_size(270.0).size_range(120.0..=560.0).resizable(true).show(ui, |ui| {
                Panel::left("sql").frame(Frame::new().inner_margin(Margin { right: 10, ..Default::default() })).default_size(400.0).size_range(240.0..=800.0).show(ui, |ui| self.sql_pane(ui));
                egui::CentralPanel::default().frame(Frame::new().inner_margin(Margin { left: 10, ..Default::default() })).show(ui, |ui| self.results_pane(ui));
            });
        }
        let canvas = Frame::new().fill(Color32::from_rgb(0xFC, 0xFD, 0xFE));
        egui::CentralPanel::default().frame(if self.main == Main::Build { canvas } else { canvas.inner_margin(8) }).show(ui, |ui| match self.main {
            Main::Build => self.canvas(ui),
            Main::Plan => self.plan_ui(ui),
            Main::Map => self.map_ui(ui),
        });

        self.adder_ui(&ctx);
        self.connect_dialog(&ctx);
        self.confirm_dialog(&ctx);
        self.note_ui(&ctx);
        self.save_session(false);
        if (self.graph != self.saved.0 || self.typed != self.saved.1) && self.save_to.is_some() {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
    }
}

fn word_help(ui: &mut Ui, it: &catalogue::Item) {
    ui.add_space(6.0);
    if !it.desc.is_empty() {
        ui.label(&it.desc);
    }
    if !it.syntax.is_empty() {
        ui.colored_label(MUTED, "Official syntax");
        Frame::new().fill(Color32::WHITE).stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(&it.syntax).monospace().size(11.5)).wrap());
        });
    }
}

/// Capital words, and reserved words in any case.
fn is_keyword(t: &str) -> bool {
    let caps = |c: char| c.is_ascii_uppercase() || c == '_' || c.is_ascii_digit();
    t.len() > 1 && t.starts_with(|c: char| c.is_ascii_alphabetic()) && (t.chars().all(caps) || catalogue::is_reserved(&t.to_uppercase(), Dialect::SqlServer) || catalogue::is_reserved(&t.to_uppercase(), Dialect::Postgres))
}

/// Colours each keyword like its bubble.
pub fn highlight(sql: &str) -> LayoutJob {
    let mut job = LayoutJob::default();
    let font = FontId::monospace(14.0);
    let mut put = |t: &str, c: Color32| job.append(t, 0.0, TextFormat { font_id: font.clone(), color: c, ..Default::default() });
    let green = Color32::from_rgb(0x2B, 0x7A, 0x3D);
    let mut rest = sql;
    while let Some(c) = rest.chars().next() {
        let end = if c == '\'' {
            rest[1..].find('\'').map_or(rest.len(), |i| i + 2)
        } else if rest.starts_with("--") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            rest.find("*/").map_or(rest.len(), |i| i + 2)
        } else if c.is_alphanumeric() || c == '_' {
            rest.find(|c: char| !c.is_alphanumeric() && c != '_').unwrap_or(rest.len())
        } else {
            c.len_utf8()
        };
        let t = &rest[..end];
        let col = if c == '\'' {
            BAD
        } else if t.starts_with("--") || t.starts_with("/*") {
            green
        } else if is_keyword(t) {
            // Words such as BY only exist inside longer phrases; they get the query colour.
            let cat = catalogue::find(&t.to_uppercase()).map(|i| items()[i].cat).filter(|c| *c < 15).unwrap_or(0);
            darken(color(cat), 0.62)
        } else if t == GAP || "‹›".contains(c) {
            BAD
        } else {
            INK
        };
        put(t, col);
        rest = &rest[end..];
    }
    job
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
    fn on_exit(&mut self) {
        self.save_session(true);
    }
}
