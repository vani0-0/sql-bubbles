//! Drives the real window with a simulated mouse and keyboard.
//! Set BUBBLES_SHOTS to a folder to also save screenshots.
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2, vec2};
use egui_kittest::{Harness, kittest::Queryable};

use crate::{
    app::{App, Main, EXAMPLES, Status, needs_confirming},
    canvas,
    catalogue::{self, Dialect},
    db::{Config, Kind, Session},
    sql::{Graph, Id},
};

type H = Harness<'static, App>;

fn window() -> H {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(200).build_eframe(|cc| App::new(&cc.egui_ctx, false));
    h.run_steps(4);
    h
}

fn empty() -> H {
    let mut h = window();
    h.state_mut().graph = Graph::default();
    h.state_mut().graph.outline("#START");
    h.state_mut().fit_next = true;
    h.run_steps(3);
    h
}

fn shot(h: &mut H, name: &str) {
    if let Some(dir) = std::env::var_os("BUBBLES_SHOTS") {
        h.render().expect("renders").save(std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
    }
}

fn find(h: &H, word: &str) -> Id {
    *h.state().graph.nodes.iter().find(|(_, n)| n.word == word).unwrap_or_else(|| panic!("no bubble {word}")).0
}

/// Screen positions of a bubble's middle and of its port.
fn spots(h: &H, id: Id) -> (Pos2, Pos2) {
    let a = h.state();
    let n = &a.graph.nodes[&id];
    let w = canvas::width(&h.ctx, n);
    let at = |x: f32| a.view.to_screen(a.canvas_rect, pos2(x, n.y));
    (at(n.x + w / 2.0), at(n.x + w + 7.0))
}

fn button(h: &mut H, pos: Pos2, down: bool) {
    h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
    h.run_steps(1);
}
fn click(h: &mut H, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.run_steps(1);
    button(h, p, true);
    button(h, p, false);
    h.run_steps(2);
}
fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.event(Event::PointerMoved(from));
    h.run_steps(1);
    button(h, from, true);
    for i in 1..=6 {
        h.event(Event::PointerMoved(from + (to - from) * (i as f32 / 6.0)));
        h.run_steps(1);
    }
    button(h, to, false);
    h.run_steps(2);
}
fn type_text(h: &mut H, t: &str) {
    h.event(Event::Text(t.into()));
    h.run_steps(2);
}
fn key(h: &mut H, k: Key) {
    h.key_press(k);
    h.run_steps(3);
}
/// Clicks the port of `parent`, types a word and presses Enter.
fn branch(h: &mut H, parent: &str, word: &str) {
    let id = find(h, parent);
    let (_, port) = spots(h, id);
    click(h, port);
    assert!(h.state().adder.is_some(), "clicking the port of {parent} opens the add box");
    h.run_steps(2);
    type_text(h, word);
    key(h, Key::Enter);
    h.state_mut().fit_next = true;
    h.run_steps(2);
}

#[test]
fn opens_with_a_working_example() {
    let mut h = window();
    assert!(h.state().sql().contains("SUM(Sales) OVER (PARTITION BY ProductID"), "{}", h.state().sql());
    assert_eq!(h.state().problems, []);
    shot(&mut h, "1-start");
}

#[test]
fn builds_a_query_with_mouse_and_keyboard() {
    let mut h = empty();
    branch(&mut h, "#START", "select");
    branch(&mut h, "SELECT", "Country");
    branch(&mut h, "SELECT", "count");
    branch(&mut h, "#START", "from");
    branch(&mut h, "FROM", "Sales.Customers");
    branch(&mut h, "#START", "group by");
    branch(&mut h, "GROUP BY", "Country");
    assert_eq!(h.state().sql(), "SELECT Country, COUNT(*)\nFROM Sales.Customers\nGROUP BY Country");
    // Undo and redo
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(!h.state().sql().contains("GROUP BY Country"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    h.run_steps(3);
    assert!(h.state().sql().ends_with("GROUP BY Country"));
}

#[test]
fn dragging_reorders_disconnects_and_connects() {
    let mut h = empty();
    h.state_mut().graph = Graph::default();
    h.state_mut().graph.outline("#START\n SELECT\n  'aaa\n  'bbb\n  'ccc\n FROM\n  't");
    h.state_mut().fit_next = true;
    h.run_steps(3);
    assert_eq!(h.state().sql(), "SELECT aaa, bbb, ccc\nFROM t");

    let (a, c) = (find(&h, "aaa"), find(&h, "ccc"));
    let (from, below) = (spots(&h, a).0, spots(&h, c).0 + vec2(0.0, 26.0));
    drag(&mut h, from, below);
    assert_eq!(h.state().sql(), "SELECT bbb, ccc, aaa\nFROM t", "dragging down reorders");

    let from = spots(&h, a).0;
    drag(&mut h, from, from + vec2(330.0, 0.0));
    assert_eq!(h.state().sql(), "SELECT bbb, ccc\nFROM t", "dragging far away disconnects");
    assert_eq!(h.state().graph.nodes[&a].parent, None);
    shot(&mut h, "2-loose");

    let (from, select) = (spots(&h, a).0, find(&h, "SELECT"));
    let to = spots(&h, select).0;
    drag(&mut h, from, to);
    assert_eq!(h.state().sql(), "SELECT bbb, ccc, aaa\nFROM t", "dropping on a bubble connects");

    // Pull a wire from t back to a loose bubble.
    let wire_end = spots(&h, a).0;
    let port = spots(&h, find(&h, "t")).1;
    drag(&mut h, port, wire_end);
    assert_eq!(h.state().sql(), "SELECT bbb, ccc\nFROM t aaa", "a pulled wire connects");

    // Click the middle of the wire to cut it.
    let (t, n) = (spots(&h, find(&h, "t")).1, h.state().graph.nodes[&a].clone());
    let left = h.state().view.to_screen(h.state().canvas_rect, pos2(n.x, n.y));
    click(&mut h, t + (left - t) * 0.5);
    assert_eq!(h.state().sql(), "SELECT bbb, ccc\nFROM t", "clicking a wire cuts it");
}

#[test]
fn value_bubbles_are_typed_in_place_and_deleted() {
    let mut h = empty();
    branch(&mut h, "#START", "select");
    let port = spots(&h, find(&h, "SELECT")).1;
    drag(&mut h, port, port + vec2(200.0, 60.0));
    assert!(h.state().adder.is_some(), "a wire dropped on empty space asks what to add");
    type_text(&mut h, "'O Brien'");
    key(&mut h, Key::Enter);
    assert_eq!(h.state().sql(), "SELECT 'O Brien'");
    key(&mut h, Key::Delete);
    assert_eq!(h.state().sql(), "SELECT");
}

#[test]
fn palette_adds_by_click_and_by_drag() {
    let mut h = empty();
    let start = find(&h, "#START");
    h.state_mut().selected = Some(start);
    h.run_steps(1);
    h.get_by_label("SELECT").click();
    h.run_steps(3);
    assert_eq!(h.state().sql(), "SELECT");
    let from = h.get_by_label("WHERE").rect().center();
    let to = spots(&h, start).0;
    drag(&mut h, from, to);
    assert!(h.state().sql().contains("WHERE"), "{}", h.state().sql());
}

#[test]
fn map_shows_everything() {
    let mut h = window();
    h.state_mut().main = Main::Map;
    h.run_steps(3);
    shot(&mut h, "3-map");
    h.get_by_label("Open all").click();
    let t = std::time::Instant::now();
    h.run_steps(4);
    println!("open-all: {:?} per frame", t.elapsed() / 4);
    shot(&mut h, "4-map-all");
    // Zoomed in, the words can be read.
    let v = &mut h.state_mut().map.view;
    v.zoom = 0.8;
    v.offset = vec2(60.0, 420.0);
    h.run_steps(2);
    shot(&mut h, "4-map-zoom");
    h.get_by_label("Close all").click();
    h.run_steps(3);
    h.state_mut().map.search = "RANK".into();
    h.run_steps(3);
    shot(&mut h, "5-map-search");
}

#[test]
fn every_category_opens_without_trouble() {
    let mut h = window();
    for d in [Kind::SqlServer, Kind::Postgres] {
        h.state_mut().config.kind = d;
        for c in &catalogue::CATEGORIES {
            h.get_all_by_label(c.name).next().unwrap().click();
            h.run_steps(2);
        }
    }
}

#[test]
fn risky_sql_asks_first() {
    let s = |q, safe| needs_confirming(q, safe).is_some();
    assert!(!s("SELECT 'DROP TABLE x' AS [delete] -- update\nFROM t", false));
    assert!(s("DELETE FROM t", false) && s("select 1; drop table t", false) && s("SELECT 1 INTO x", false));
    assert!(!s("DELETE FROM t", true), "safe mode undoes it");
    assert!(s("DELETE FROM t; COMMIT", true) && s("EXEC sp_x", true));
}

fn wait(h: &mut H, what: &str, done: impl Fn(&App) -> bool) {
    let t = std::time::Instant::now();
    while !done(h.state()) {
        assert!(t.elapsed().as_secs() < 25, "timed out: {what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
        h.run_steps(1);
    }
    h.run_steps(3);
}

/// Needs the course database SalesDB on .\SQLEXPRESS. Only reads from it.
#[test]
#[ignore]
fn live_examples_run_on_salesdb() {
    let mut h = window();
    h.state_mut().config = Config { database: "SalesDB".into(), ..Default::default() };
    h.state_mut().connect();
    wait(&mut h, "connect", |a| matches!(a.status, Status::Online(_)));
    assert!(h.state().info.tables.iter().any(|t| t.name == "Orders" && t.columns.iter().any(|c| c.0 == "Sales")));
    // The last example inserts, so it is only compiled, in the test below.
    for i in 0..EXAMPLES.len() - 1 {
        let ctx = h.ctx.clone();
        h.state_mut().load_example(&ctx, i);
        h.state_mut().outcome = None;
        h.run_steps(3);
        assert_eq!(h.state().problems, [], "{}", EXAMPLES[i].0);
        h.key_press(Key::F5);
        h.run_steps(1);
        wait(&mut h, EXAMPLES[i].0, |a| a.outcome.is_some());
        let o = h.state().outcome.clone().unwrap();
        assert_eq!(o.error, None, "{}\n{}", EXAMPLES[i].0, h.state().sql());
        assert!(!o.sets[0].rows.is_empty());
        shot(&mut h, &format!("live-{i}"));
    }
    // Suggestions know the real columns.
    let ctx = h.ctx.clone();
    h.state_mut().load_example(&ctx, 1);
    h.run_steps(3);
    let select = find(&h, "SELECT");
    let names: Vec<String> = h.state().suggest(Some(select), "").into_iter().map(|s| s.0.word).collect();
    assert!(names.contains(&"o.OrderDate".into()) && names.contains(&"p.Price".into()), "{names:?}");
    let port = spots(&h, select).1;
    click(&mut h, port);
    shot(&mut h, "live-suggest");
}

#[test]
#[ignore]
fn live_insert_example_compiles_and_bad_login_is_explained() {
    let mut s = Session::open(&Config { database: "SalesDB".into(), ..Default::default() }).unwrap();
    let mut g = Graph::default();
    g.outline(EXAMPLES[6].1);
    let mut b = vec!["SET NOEXEC ON".to_string()];
    b.extend(g.statements(Dialect::SqlServer));
    b.push("SET NOEXEC OFF".into());
    assert_eq!(s.run(&b, true).error, None);

    let mut h = window();
    h.state_mut().config = Config { database: "no_such_db".into(), ..Default::default() };
    h.state_mut().connect();
    wait(&mut h, "refusal", |a| a.status == Status::Offline);
    shot(&mut h, "live-refused");

    // Changes ask first when safe mode is off. Cancelled here, so nothing is sent.
    let mut h = window();
    h.state_mut().config = Config { database: "SalesDB".into(), ..Default::default() };
    h.state_mut().connect();
    wait(&mut h, "connect", |a| matches!(a.status, Status::Online(_)));
    let ctx = h.ctx.clone();
    h.state_mut().load_example(&ctx, 6);
    h.state_mut().safe = false;
    h.run_steps(3);
    key(&mut h, Key::F5);
    shot(&mut h, "live-confirm");
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().outcome.is_none() && !h.state().running);
}

/// Replaces everything in the SQL box, like Ctrl+A and paste.
fn retype(h: &mut H, sql: &str) {
    h.get_by_role(eframe::egui::accesskit::Role::MultilineTextInput).focus();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(2);
    h.event(Event::Paste(sql.into()));
    h.run_steps(3);
}

#[test]
fn typed_sql_becomes_bubbles() {
    let mut h = window();
    let sql = "-- my first query\nselect Country, count(*) as n\nfrom Sales.Customers\nwhere Score > 100";
    retype(&mut h, sql);
    let words = |h: &H| h.state().graph.nodes.values().map(|n| n.word.clone()).collect::<Vec<_>>();
    assert!(["SELECT", "COUNT", "WHERE", ">", "Sales.Customers"].iter().all(|w| words(&h).contains(&w.to_string())), "{:?}", words(&h));
    assert_eq!(h.state().sql(), "SELECT Country, COUNT(*) AS n\nFROM Sales.Customers\nWHERE Score > 100");
    assert_eq!(h.state().typed.as_deref(), Some(sql), "the box keeps what was typed");
    assert_eq!(h.state().problems, []);
    shot(&mut h, "6-typed");

    // More typing at the end, one key at a time, also through states that are not SQL yet.
    h.key_press_modifiers(Modifiers::COMMAND, Key::End);
    h.run_steps(1);
    for c in " and Country = 'USA'\ngroup by Country".chars() {
        if c == '\n' { key(&mut h, Key::Enter) } else { h.event(Event::Text(c.to_string())) }
        h.run_steps(1);
        assert_eq!(h.state().type_error.is_some(), h.state().typed.as_ref().unwrap().matches('\'').count() % 2 == 1);
    }
    h.run_steps(2);
    assert!(h.state().sql().ends_with("WHERE Score > 100 AND Country = 'USA'\nGROUP BY Country"), "{}", h.state().sql());

    // Changing a bubble rewrites the text; undo brings the typed text back.
    let limit = find(&h, "100");
    let ctx = h.ctx.clone();
    h.state_mut().delete(&ctx, limit, false);
    h.run_steps(3);
    assert!(h.state().typed.is_none() && !h.state().sql().contains("100"));
    h.state_mut().graph.outline("");
    h.get_by_label("Undo").click();
    h.run_steps(3);
    assert!(h.state().typed.as_ref().unwrap().starts_with("-- my first query"));
    assert!(h.state().sql().contains("100"));
}

#[test]
fn unfinished_text_is_kept_and_not_run() {
    let mut h = window();
    retype(&mut h, "SELECT 'oops");
    assert!(h.state().type_error.is_some());
    assert!(h.state().sql().contains("SUM(Sales)"), "the bubbles stay as they were");
    h.key_press(Key::F5);
    h.run_steps(3);
    assert!(!h.state().running);
    shot(&mut h, "7-unfinished");
    // Emptying the box leaves a START to build on.
    retype(&mut h, " ");
    assert_eq!((h.state().graph.nodes.len(), h.state().sql()), (1, ""));
}

/// Set BUBBLES_SQL as for `reads_real_scripts`. Pastes long scripts and times the window.
#[test]
#[ignore]
fn long_scripts_stay_usable() {
    let dir = std::env::var("BUBBLES_SQL").expect("BUBBLES_SQL is set");
    for f in ["26_Performance_Optimization", "22_Stored_Procedures", "12_Case_Statements"] {
        let sql = std::fs::read_to_string(format!("{dir}/sql-ultimate-course-main/scripts/{f}.sql")).unwrap();
        let mut h = window();
        retype(&mut h, &sql);
        let n = h.state().graph.nodes.len();
        let t = std::time::Instant::now();
        h.event(Event::Text("x".into()));
        h.run_steps(1);
        let typing = t.elapsed();
        let t = std::time::Instant::now();
        h.run_steps(5);
        println!("{f}: {n} bubbles, {typing:?} per key, {:?} per frame", t.elapsed() / 5);
        shot(&mut h, &format!("8-{f}"));
    }
}

/// Needs SalesDB on .\SQLEXPRESS. Only reads from it.
#[test]
#[ignore]
fn live_execution_plan() {
    let mut h = window();
    h.state_mut().config = Config { database: "SalesDB".into(), ..Default::default() };
    h.state_mut().connect();
    wait(&mut h, "connect", |a| matches!(a.status, Status::Online(_)));
    h.get_by_label("Execution plan").click();
    h.run_steps(3);
    shot(&mut h, "plan-0-empty");
    retype(&mut h, "SELECT TOP 5 c.FirstName, p.Product, SUM(o.Sales) AS Total\nFROM Sales.Orders AS o\nJOIN Sales.Customers AS c ON c.CustomerID = o.CustomerID\nJOIN Sales.Products AS p ON p.ProductID = o.ProductID\nWHERE o.Sales > 10\nGROUP BY c.FirstName, p.Product\nORDER BY Total DESC");
    h.key_press_modifiers(Modifiers::COMMAND, Key::L);
    h.run_steps(1);
    wait(&mut h, "estimate", |a| !a.running);
    assert_eq!(h.state().plan.error, None);
    assert!(h.state().outcome.is_none(), "an estimate runs nothing");
    let steps = &h.state().plan.plans[0].steps;
    for t in ["Sales.Orders", "Sales.Customers", "Sales.Products"] {
        assert!(steps.iter().any(|s| s.object == t), "{t}");
    }
    shot(&mut h, "plan-1-estimate");
    h.get_by_label("Run and measure").click();
    h.run_steps(1);
    wait(&mut h, "measure", |a| !a.running);
    assert_eq!(h.state().outcome.as_ref().unwrap().sets[0].rows.len(), 5);
    assert_eq!(h.state().plan.plans[0].steps[0].rows, Some(5.0));
    let spot = h.state().plan.spots.iter().find(|s| s.1 == 2).unwrap().2.center();
    click(&mut h, spot);
    assert_eq!(h.state().plan.picked, Some((0, 2)));
    shot(&mut h, "plan-2-measured");
    // Two statements, one of them broken afterwards.
    retype(&mut h, "SELECT * FROM Sales.Orders WHERE OrderID = 3;\nSELECT Country, AVG(Score) FROM Sales.Customers GROUP BY Country;");
    h.key_press_modifiers(Modifiers::COMMAND, Key::L);
    h.run_steps(1);
    wait(&mut h, "two", |a| !a.running);
    assert_eq!(h.state().plan.plans.len(), 2);
    shot(&mut h, "plan-3-two");
    retype(&mut h, "SELECT * FROM Sales.Nothing");
    h.key_press_modifiers(Modifiers::COMMAND, Key::L);
    h.run_steps(1);
    wait(&mut h, "error", |a| !a.running);
    assert!(h.state().plan.error.as_ref().unwrap().contains("Sales.Nothing"));
    assert_eq!(h.state().main, Main::Plan);
    shot(&mut h, "plan-4-error");
}

#[test]
fn add_box_grows_back_after_a_narrow_search() {
    let mut h = window();
    let from = find(&h, "SELECT");
    let port = spots(&h, from).1;
    click(&mut h, port);
    let height = |h: &H| h.ctx.memory(|m| m.area_rect(eframe::egui::Id::unique("adder"))).unwrap().height();
    h.run_steps(3);
    let first = height(&h);
    type_text(&mut h, "zzzz");
    h.run_steps(3);
    let narrow = height(&h);
    h.state_mut().adder.as_mut().unwrap().query.clear();
    h.run_steps(4);
    println!("first {first}, narrow {narrow}, again {}", height(&h));
    shot(&mut h, "9-add-box");
    assert!(first > 350.0 && height(&h) > 350.0, "first {first}, again {}", height(&h));
    let b = h.ctx.memory(|m| m.area_rect(eframe::egui::Id::unique("adder"))).unwrap();
    assert!(h.ctx.content_rect().contains_rect(b), "stays inside the window: {b:?}");
}
