//! The bubble graph and the generator that turns it into SQL.
//!
//! Bubbles form trees. A bubble's branches are read top to bottom by their position on the
//! canvas, so moving a bubble up or down changes the query, as in Scratch.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::catalogue::{self, Dialect, Style, YOUR_DATA};

pub type Id = u32;

/// Stands in for a branch that has not been connected yet.
pub const GAP: &str = "‹?›";

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
pub struct Node {
    pub word: String,
    pub style: Style,
    pub cat: usize,
    pub x: f32,
    pub y: f32,
    pub parent: Option<Id>,
    /// Adds `AS alias`.
    #[serde(default)]
    pub alias: String,
}

#[derive(Clone, Serialize, Deserialize, Default, PartialEq, Debug)]
pub struct Graph {
    pub nodes: BTreeMap<Id, Node>,
    pub next: Id,
}

/// Words that follow the thing they are connected to, in the order SQL wants them.
const TRAILING: [&str; 17] = [
    "WITHIN GROUP", "FILTER", "IGNORE NULLS", "RESPECT NULLS", "OVER", "PRECEDING", "FOLLOWING",
    "AT TIME ZONE", "COLLATE", "AS", "ASC", "DESC", "NULLS FIRST", "NULLS LAST", "PERCENT", "WITH TIES", "ROWS ONLY",
];
fn trailing(n: &Node) -> Option<usize> {
    if n.style == Style::Method {
        return Some(0);
    }
    TRAILING.iter().position(|w| *w == n.word && n.style != Style::Text)
}

fn indent(s: &str) -> String {
    s.lines().map(|l| format!("    {l}")).collect::<Vec<_>>().join("\n")
}

fn or_gap(s: Option<&String>) -> &str {
    s.map_or(GAP, |s| s.as_str())
}

/// Quotes an identifier only when it needs it.
pub fn quote_ident(name: &str, d: Dialect) -> String {
    let plain = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && (d == Dialect::SqlServer || !name.chars().any(|c| c.is_ascii_uppercase()))
        && !catalogue::is_reserved(name, d);
    if plain {
        name.to_owned()
    } else if d == Dialect::SqlServer {
        format!("[{}]", name.replace(']', "]]"))
    } else {
        format!("\"{}\"", name.replace('"', "\"\""))
    }
}

/// Binding strength of an operator: higher binds tighter.
pub fn infix_level(word: &str) -> u8 {
    match word {
        "OR" => 1,
        "AND" => 2,
        "=" | "<>" | "!=" | ">" | "<" | ">=" | "<=" | "!<" | "!>" | "LIKE" | "NOT LIKE" | "ILIKE" | "NOT ILIKE" | "SIMILAR TO" | "IN" | "NOT IN" | "BETWEEN" | "NOT BETWEEN" | "IS DISTINCT FROM"
        | "IS NOT DISTINCT FROM" => 4,
        w if w.len() > 1 && w.ends_with('=') => 4,
        "+" | "-" => 6,
        "*" | "/" | "%" => 7,
        "::" | "^" => 9,
        _ => 5,
    }
}

/// A weaker child inside a stronger parent gets brackets.
fn strength(n: &Node) -> Option<u8> {
    match (n.style, n.word.as_str()) {
        (Style::Infix, w) => Some(infix_level(w)),
        (Style::Between, w) if w.ends_with("S BETWEEN") || w == "RANGE BETWEEN" => None,
        (Style::Between | Style::InList | Style::Postfix, _) => Some(4),
        (Style::Space, "NOT") => Some(3),
        _ => None,
    }
}

impl Graph {
    pub fn add(&mut self, mut node: Node) -> Id {
        self.next += 1;
        node.parent = node.parent.filter(|p| self.nodes.contains_key(p));
        self.nodes.insert(self.next, node);
        self.next
    }

    /// Branches from top to bottom.
    pub fn children(&self, id: Id) -> Vec<Id> {
        let mut v: Vec<Id> = self.nodes.iter().filter(|(_, n)| n.parent == Some(id)).map(|(i, _)| *i).collect();
        v.sort_by(|a, b| {
            let (a, b) = (&self.nodes[a], &self.nodes[b]);
            a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x))
        });
        v
    }

    pub fn root(&self, mut id: Id) -> Id {
        while let Some(p) = self.nodes.get(&id).and_then(|n| n.parent) {
            id = p;
        }
        id
    }

    /// The bubble and everything connected after it.
    pub fn subtree(&self, id: Id) -> Vec<Id> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.children(out[i]));
            i += 1;
        }
        out
    }

    /// Connects `child` under `parent`. Refuses loops and Start bubbles.
    pub fn connect(&mut self, child: Id, parent: Id) -> bool {
        if !self.nodes.contains_key(&parent) || self.nodes[&child].style == Style::Start || self.subtree(child).contains(&parent) {
            return false;
        }
        self.nodes.get_mut(&child).unwrap().parent = Some(parent);
        true
    }

    /// Removes one bubble; its branches move up to its parent.
    pub fn remove(&mut self, id: Id) {
        let Some(gone) = self.nodes.remove(&id) else { return };
        for n in self.nodes.values_mut().filter(|n| n.parent == Some(id)) {
            n.parent = gone.parent;
        }
    }

    pub fn remove_tree(&mut self, id: Id) {
        for i in self.subtree(id) {
            self.nodes.remove(&i);
        }
    }

    /// Start bubbles, top to bottom. Each one is a statement.
    pub fn starts(&self) -> Vec<Id> {
        let mut v: Vec<Id> = self.nodes.iter().filter(|(_, n)| n.style == Style::Start).map(|(i, _)| *i).collect();
        v.sort_by(|a, b| self.nodes[a].y.total_cmp(&self.nodes[b].y));
        v
    }

    /// Each tree as its own small graph, keyed by its root. Keeps large scripts fast.
    pub fn trees(&self) -> BTreeMap<Id, Graph> {
        let mut out: BTreeMap<Id, Graph> = BTreeMap::new();
        for (id, n) in &self.nodes {
            out.entry(self.root(*id)).or_default().nodes.insert(*id, n.clone());
        }
        out
    }

    /// Moves every bubble of another graph into this one, below what is here.
    pub fn absorb(&mut self, other: Graph) {
        let (by, top) = (self.next, self.nodes.values().map(|n| n.y).fold(0.0, f32::max) + 60.0);
        for (id, mut n) in other.nodes {
            n.parent = n.parent.map(|p| p + by);
            n.y += top;
            self.nodes.insert(id + by, n);
            self.next = self.next.max(id + by);
        }
    }

    pub fn statements(&self, d: Dialect) -> Vec<String> {
        let trees = self.trees();
        self.starts().into_iter().map(|id| trees[&id].render(id, d)).filter(|s| !s.trim().is_empty()).collect()
    }

    /// What is sent to the server in one go. SQL Server forgets variables at the end of a
    /// batch, so statements after a DECLARE stay together with it until a GO.
    pub fn batches(statements: Vec<String>, d: Dialect) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut open = false;
        for s in statements {
            let first = s.split_whitespace().next().unwrap_or("").to_uppercase();
            if first == "GO" {
                open = false;
            } else if open {
                let last = out.last_mut().unwrap();
                last.push_str("\n;\n");
                last.push_str(&s);
            } else {
                open = d == Dialect::SqlServer && first == "DECLARE";
                out.push(s);
            }
        }
        out
    }

    /// Joins with commas, except around words such as DISTINCT, AS and DESC.
    fn commas(&self, kids: &[Id], parts: &[String], sep: &str) -> String {
        let mut out = String::new();
        for (i, k) in kids.iter().enumerate() {
            if i > 0 {
                let glue = self.nodes[&kids[i - 1]].style == Style::Lead || trailing(&self.nodes[k]).is_some();
                out += if glue { " " } else { sep };
            }
            out += &parts[i];
        }
        out
    }

    pub fn render(&self, id: Id, d: Dialect) -> String {
        let (core, tail) = self.split(id, d);
        core + &tail
    }

    /// The bubble's own text, and the words that trail it (OVER, AS, DESC). Brackets go
    /// around the first part only.
    fn split(&self, id: Id, d: Dialect) -> (String, String) {
        let n = &self.nodes[&id];
        let kids = self.children(id);
        let takes_trailing = !matches!(
            n.style,
            Style::Space | Style::List | Style::And | Style::Lead | Style::Start | Style::Query | Style::Named | Style::Paren | Style::Tuple | Style::Values | Style::Then
        ) || (n.style == Style::Paren && n.word == "( )")
            || (n.style == Style::Query && n.parent.is_some());
        let (mut tail, args): (Vec<Id>, Vec<Id>) = kids.into_iter().partition(|k| takes_trailing && trailing(&self.nodes[k]).is_some());
        tail.sort_by_key(|k| trailing(&self.nodes[k]));

        let mut out = String::new();
        for t in tail {
            if self.nodes[&t].style != Style::Method {
                out.push(' ');
            }
            out += &self.render(t, d);
        }
        if !n.alias.trim().is_empty() && n.style != Style::Start {
            out += &format!(" AS {}", quote_ident(n.alias.trim(), d));
        }
        (self.body(n, &args, d), out)
    }

    fn body(&self, n: &Node, args: &[Id], d: Dialect) -> String {
        let w = n.word.as_str();
        let mine = strength(n);
        let parts: Vec<String> = args
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let (core, after) = self.split(*k, d);
                let child = &self.nodes[k];
                let weaker = match (mine, strength(child)) {
                    // Later branches need brackets at equal strength: a - (b - c).
                    (Some(m), Some(c)) => {
                        let unary = self.children(*k).len() < 2 && child.style == Style::Infix;
                        !unary && (c < m || (c == m && (i > 0 || c == 4) && !(child.word == n.word && matches!(w, "AND" | "OR" | "+" | "*" | "||"))))
                    }
                    _ => n.style == Style::And && args.len() > 1 && child.word == "OR" && child.style == Style::Infix,
                };
                let nested_query = child.style == Style::Query
                    && child.word != "#STATEMENT"
                    && !(matches!(n.style, Style::Paren | Style::InList | Style::Wrap | Style::Start | Style::Named | Style::Query) && !(n.style == Style::InList && i == 0))
                    && !(n.style == Style::Space && !(w.ends_with("JOIN") || w.ends_with("APPLY") || matches!(w, "FROM" | "USING" | "LATERAL" | "NOT" | "ELSE" | "THEN" | "PRINT" | "RETURN" | "LIMIT" | "OFFSET")));
                if nested_query {
                    format!("(\n{}\n){after}", indent(&core))
                } else if weaker {
                    format!("({core}){after}")
                } else {
                    core + &after
                }
            })
            .collect();
        let mut parts = parts;
        for i in 1..args.len() {
            // Statements in a row are kept apart by semicolons.
            if self.nodes[&args[i - 1]].word == "#STATEMENT" && self.nodes[&args[i]].word == "#STATEMENT" {
                parts[i - 1].push(';');
            }
        }
        let parts = parts;
        let multi = parts.iter().any(|p| p.contains('\n'));
        let bracket = |inner: String| if inner.contains('\n') { format!("(\n{}\n)", indent(&inner)) } else { format!("({inner})") };
        let with = |rest: String| if rest.is_empty() { w.to_owned() } else { format!("{w} {rest}") };

        // Nothing is dropped silently: branches beyond what a word takes are still written out.
        let beyond = |max: usize| parts.iter().skip(max).fold(String::new(), |s, p| s + " " + p);

        match n.style {
            Style::Start | Style::Query => {
                // SQL Server insists on a semicolon after MERGE.
                let merge = args.first().is_some_and(|k| matches!(self.nodes[k].word.as_str(), "MERGE" | "MERGE INTO"));
                parts.join("\n") + if merge && d == Dialect::SqlServer { ";" } else { "" }
            }
            Style::Named => format!("{} AS (\n{}\n)", w, indent(&parts.join("\n"))),
            Style::Space => {
                let mut s = w.to_owned();
                for (k, p) in args.iter().zip(&parts) {
                    s.push(if self.nodes[k].style == Style::Query && !p.starts_with('(') { '\n' } else { ' ' });
                    s += p;
                }
                s
            }
            Style::Lead if w == "DISTINCT ON" => format!("{w} ({})", parts.join(", ")),
            Style::Lead if w == "TOP" => with(parts.join(" ")),
            Style::List | Style::Lead => {
                let line = self.commas(args, &parts, ", ");
                let clause = matches!(w, "SELECT" | "SET" | "WITH" | "WITH RECURSIVE");
                if clause && args.len() > 1 && (multi || line.len() > 50) && n.style == Style::List {
                    // DISTINCT and TOP stay on the SELECT line.
                    let lead = args.iter().take_while(|k| self.nodes[k].style == Style::Lead).count();
                    let head = std::iter::once(w).chain(parts[..lead].iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
                    let body = self.commas(&args[lead..], &parts[lead..], ",\n");
                    if w.starts_with("WITH") { format!("{head} {body}") } else { format!("{head}\n{}", indent(&body)) }
                } else {
                    with(line)
                }
            }
            Style::And => with(parts.join(if multi || parts.concat().len() > 60 { "\n    AND " } else { " AND " })),
            Style::Func if w == "COUNT" && parts.is_empty() => "COUNT(*)".into(),
            Style::Func => format!("{w}{}", bracket(self.commas(args, &parts, ", "))),
            Style::FuncAs | Style::FuncFrom => {
                let mid = if n.style == Style::FuncAs { "AS" } else { "FROM" };
                match parts.len() {
                    0 | 1 => format!("{w}({} {mid} {GAP})", or_gap(parts.first())),
                    _ => format!("{w}({} {mid} {})", parts[0], parts[1..].join(" ")),
                }
            }
            Style::Infix => match parts.len() {
                0 => w.to_owned(),
                1 if matches!(w, "-" | "+" | "~") => format!("{w}{}", parts[0]),
                1 => format!("{} {w} {GAP}", parts[0]),
                _ if w == "::" => parts.join("::"),
                _ if matches!(w, "AND" | "OR") && (multi || parts.concat().len() > 70) => parts.join(&format!("\n    {w} ")),
                _ => parts.join(&format!(" {w} ")),
            },
            Style::Postfix => format!("{} {w}{}", or_gap(parts.first()), beyond(1)),
            Style::Between if w != "BETWEEN" && w != "NOT BETWEEN" => format!("{w} {} AND {}{}", or_gap(parts.first()), or_gap(parts.get(1)), beyond(2)),
            Style::Between => format!("{} {w} {} AND {}{}", or_gap(parts.first()), or_gap(parts.get(1)), or_gap(parts.get(2)), beyond(3)),
            Style::InList => {
                let rest = if parts.len() > 1 { parts[1..].join(", ") } else { GAP.into() };
                format!("{} {w} {}", or_gap(parts.first()), bracket(rest))
            }
            Style::Paren => {
                let inner = bracket(parts.join(if multi { "\n" } else { " " }));
                if w == "( )" { inner } else { format!("{w} {inner}") }
            }
            Style::Tuple => {
                let sep = if parts.iter().map(String::len).sum::<usize>() > 60 { ",\n" } else { ", " };
                let inner = bracket(self.commas(args, &parts, sep));
                if w == "( , )" { inner } else { format!("{w} {inner}") }
            }
            Style::Values => {
                if args.iter().any(|k| self.nodes[k].word == "( , )") {
                    if parts.len() == 1 { with(parts[0].clone()) } else { format!("{w}\n{}", indent(&parts.join(",\n"))) }
                } else {
                    format!("{w} ({})", parts.join(", "))
                }
            }
            Style::Wrap => {
                let end = match w {
                    "BEGIN TRY" => "END TRY",
                    "BEGIN CATCH" => "END CATCH",
                    _ => "END",
                };
                if parts.is_empty() { format!("{w}\n{end}") } else { format!("{w}\n{}\n{end}", indent(&parts.join("\n"))) }
            }
            Style::Then if args.iter().any(|k| self.nodes[k].word == "THEN") => with(parts.join(" ")),
            Style::Then => match parts.len() {
                0 | 1 => format!("{w} {} THEN {GAP}", or_gap(parts.first())),
                l => format!("{w} {} THEN {}", parts[..l - 1].join(" AND "), parts[l - 1]),
            },
            Style::Type if parts.is_empty() => w.to_owned(),
            Style::Type | Style::Method => format!("{w}({})", parts.join(", ")),
            Style::Text => {
                let t = if w.trim().is_empty() { GAP } else { w.trim() };
                std::iter::once(t).chain(parts.iter().map(String::as_str)).collect::<Vec<_>>().join(" ")
            }
        }
    }

    /// Things worth fixing before running, in plain words.
    pub fn problems(&self, d: Dialect) -> Vec<(Id, String)> {
        let trees = self.trees();
        self.starts().into_iter().flat_map(|s| trees[&s].tree_problems(s, d)).collect()
    }

    fn tree_problems(&self, start: Id, d: Dialect) -> Vec<(Id, String)> {
        let mut out = Vec::new();
        // MERGE and ON CONFLICT write UPDATE and INSERT without a table name.
        let merge = self.nodes.values().any(|n| n.word.starts_with("MERGE") || n.word.contains("DO UPDATE"));
        {
            for id in self.subtree(start) {
                let n = &self.nodes[&id];
                let kids = self.children(id);
                let args = kids.iter().filter(|k| trailing(&self.nodes[k]).is_none()).count();
                let need = match n.style {
                    Style::Infix if matches!(n.word.as_str(), "*" | "-" | "+" | "~") => 0,
                    Style::Infix | Style::FuncAs | Style::FuncFrom | Style::InList | Style::Then => 2,
                    Style::Between if n.word.ends_with("S BETWEEN") || n.word == "RANGE BETWEEN" => 2,
                    Style::Between => 3,
                    Style::Postfix => 1,
                    Style::List | Style::And | Style::Values | Style::Wrap => 1,
                    Style::Space if matches!(n.word.as_str(), "FROM" | "AS" | "INSERT INTO" | "DELETE FROM") || n.word.ends_with("JOIN") => 1,
                    Style::Space if n.word == "UPDATE" && !merge => 1,
                    _ => 0,
                };
                // PRECEDING and friends count as real branches of a frame.
                let have = if n.style == Style::Between { kids.len() } else { args };
                if have < need {
                    let more = need - have;
                    out.push((id, format!("{} needs {} more {}.", n.word, more, if more == 1 { "branch" } else { "branches" })));
                }
                let max = match n.style {
                    Style::Postfix => 1,
                    Style::Between => need,
                    _ => usize::MAX,
                };
                if have > max {
                    out.push((id, format!("{} takes only {max} branch{}. Disconnect the rest.", n.word, if max == 1 { "" } else { "es" })));
                }
                if n.style == Style::Text && n.word.trim().is_empty() {
                    out.push((id, "This value is empty. Double-click it to type.".into()));
                }
                if n.word.ends_with("JOIN") && !matches!(n.word.as_str(), "CROSS JOIN" | "NATURAL JOIN") && have >= 1
                    && !kids.iter().any(|k| matches!(self.nodes[k].word.as_str(), "ON" | "USING"))
                {
                    out.push((id, format!("{} needs an ON bubble with the matching rule.", n.word)));
                }
                if !matches!(n.style, Style::Text | Style::Start | Style::Query | Style::Named)
                    && let Some(i) = catalogue::find(&n.word)
                    && catalogue::items()[i].dialects & d.bit() == 0
                {
                    let hint = match (n.word.as_str(), d) {
                        ("LIMIT", Dialect::SqlServer) => " Use TOP under SELECT.",
                        ("TOP", Dialect::Postgres) => " Use LIMIT at the end.",
                        ("ISNULL", Dialect::Postgres) => " Use COALESCE.",
                        _ => "",
                    };
                    out.push((id, format!("{} is not a {} word.{hint}", n.word, d.name())));
                }
                if matches!(n.style, Style::Start | Style::Query | Style::Named) {
                    let mut last = (0, "");
                    for k in &kids {
                        let word = self.nodes[k].word.as_str();
                        let rank = match word {
                            "WITH" | "WITH RECURSIVE" => 1,
                            "SELECT" => 2,
                            "INTO" => 3,
                            "FROM" => 4,
                            w if w.ends_with("JOIN") || w.ends_with("APPLY") => 5,
                            "WHERE" => 6,
                            "GROUP BY" => 7,
                            "HAVING" => 8,
                            "ORDER BY" => 9,
                            "LIMIT" | "OFFSET" => 10,
                            _ => {
                                last = (0, "");
                                continue;
                            }
                        };
                        if rank < last.0 {
                            out.push((*k, format!("{word} must come before {}. Drag it higher.", last.1)));
                        } else {
                            last = (rank, word);
                        }
                    }
                }
            }
        }
        out
    }

    /// Lays a tree out neatly to the right of its root, keeping the order of branches.
    pub fn tidy(&mut self, root: Id, width: &impl Fn(&Node) -> f32) {
        const ROW: f32 = 46.0;
        fn walk(g: &mut Graph, id: Id, x: f32, top: f32, width: &impl Fn(&Node) -> f32) -> f32 {
            let kids = g.children(id);
            let next_x = x + width(&g.nodes[&id]) + 56.0;
            let mut y = top;
            for k in &kids {
                y = walk(g, *k, next_x, y, width);
            }
            let bottom = y.max(top + ROW);
            let cy = match (kids.first(), kids.last()) {
                (Some(a), Some(b)) => (g.nodes[a].y + g.nodes[b].y) / 2.0,
                _ => top,
            };
            let n = g.nodes.get_mut(&id).unwrap();
            (n.x, n.y) = (x, cy);
            bottom
        }
        let (x0, y0) = (self.nodes[&root].x, self.nodes[&root].y);
        walk(self, root, x0, y0, width);
        let dy = y0 - self.nodes[&root].y;
        for i in self.subtree(root) {
            self.nodes.get_mut(&i).unwrap().y += dy;
        }
    }

    /// Text for a column, value or table bubble.
    pub fn text(word: impl Into<String>) -> Node {
        Node { word: word.into(), style: Style::Text, cat: YOUR_DATA, x: 0.0, y: 0.0, parent: None, alias: String::new() }
    }

    /// A bubble for any catalogue word, or for the built-in #START, #SUBQUERY and #STATEMENT bubbles.
    pub fn word(word: &str) -> Node {
        let mut n = Self::text(word);
        match word {
            "#START" => (n.style, n.cat) = (Style::Start, 0),
            "#SUBQUERY" | "#STATEMENT" => (n.style, n.cat) = (Style::Query, 0),
            _ => {
                if let Some(i) = catalogue::find(word) {
                    let it = &catalogue::items()[i];
                    (n.style, n.cat) = (it.style, it.cat);
                }
            }
        }
        n
    }

    /// Builds a tree from an indented outline, used by the examples and tests.
    /// `'text` is a value, `=name` a named query, `word | alias` sets an alias.
    pub fn outline(&mut self, text: &str) -> Vec<Id> {
        let mut stack: Vec<(usize, Id)> = Vec::new();
        let mut starts = Vec::new();
        let mut y = self.nodes.values().map(|n| n.y).fold(-60.0, f32::max) + 60.0;
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            let depth = line.len() - line.trim_start().len();
            let (word, alias) = line.trim().split_once(" | ").unwrap_or((line.trim(), ""));
            let mut n = if let Some(v) = word.strip_prefix('\'') {
                Self::text(v)
            } else if let Some(v) = word.strip_prefix('=').filter(|v| !v.is_empty()) {
                Node { style: Style::Named, cat: 0, ..Self::text(v) }
            } else {
                Self::word(word)
            };
            n.alias = alias.into();
            while stack.last().is_some_and(|(d, _)| *d >= depth) {
                stack.pop();
            }
            n.parent = stack.last().map(|s| s.1);
            n.y = y;
            y += 1.0;
            let root = n.parent.is_none();
            let id = self.add(n);
            if root {
                starts.push(id);
            }
            stack.push((depth, id));
        }
        starts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sql(outline: &str, d: Dialect) -> String {
        let mut g = Graph::default();
        g.outline(outline);
        g.statements(d).join("\n;\n")
    }
    fn ms(outline: &str) -> String {
        sql(outline, Dialect::SqlServer)
    }

    #[test]
    fn simple_query() {
        assert_eq!(
            ms("#START\n SELECT\n  DISTINCT\n  'Country\n FROM\n  'Sales.Customers\n   AS\n    'c\n WHERE\n  >\n   'Score\n   '500\n  IS NOT NULL\n   'Country\n ORDER BY\n  'Country\n   DESC"),
            "SELECT DISTINCT Country\nFROM Sales.Customers AS c\nWHERE Score > 500 AND Country IS NOT NULL\nORDER BY Country DESC"
        );
    }

    #[test]
    fn window_function_with_frame() {
        assert_eq!(
            ms("#START\n SELECT\n  SUM | Running\n   'Sales\n   OVER\n    PARTITION BY\n     'ProductID\n    ORDER BY\n     'OrderDate\n    ROWS BETWEEN\n     UNBOUNDED PRECEDING\n     CURRENT ROW"),
            "SELECT SUM(Sales) OVER (PARTITION BY ProductID ORDER BY OrderDate ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS Running"
        );
    }

    #[test]
    fn brackets_follow_precedence() {
        assert_eq!(ms("#START\n WHERE\n  =\n   'a\n   '1\n  OR\n   =\n    'b\n    '2\n   =\n    'c\n    '3"), "WHERE a = 1 AND (b = 2 OR c = 3)");
        assert_eq!(ms("#START\n SELECT\n  *\n   +\n    'a\n    'b\n   'c"), "SELECT (a + b) * c");
        assert_eq!(ms("#START\n SELECT\n  -\n   'a\n   -\n    'b\n    'c"), "SELECT a - (b - c)");
        assert_eq!(ms("#START\n SELECT\n  *"), "SELECT *");
    }

    #[test]
    fn lists_ranges_and_case() {
        assert_eq!(ms("#START\n WHERE\n  IN\n   'Country\n   ''USA'\n   ''Germany'"), "WHERE Country IN ('USA', 'Germany')");
        assert_eq!(ms("#START\n WHERE\n  BETWEEN\n   'Score\n   '1\n   '9"), "WHERE Score BETWEEN 1 AND 9");
        assert_eq!(
            ms("#START\n SELECT\n  CASE | Size\n   WHEN\n    >\n     'Sales\n     '50\n    ''High'\n   ELSE\n    ''Low'"),
            "SELECT CASE\n    WHEN Sales > 50 THEN 'High'\n    ELSE 'Low'\nEND AS Size"
        );
        assert_eq!(ms("#START\n SELECT\n  CAST\n   'Score\n   VARCHAR\n    '10"), "SELECT CAST(Score AS VARCHAR(10))");
        assert_eq!(ms("#START\n SELECT\n  COUNT\n   DISTINCT\n   'Country"), "SELECT COUNT(DISTINCT Country)");
    }

    #[test]
    fn subqueries_ctes_and_sets() {
        assert_eq!(ms("#START\n SELECT\n  *\n FROM\n  #SUBQUERY | t\n   SELECT\n    '1"), "SELECT *\nFROM (\n    SELECT 1\n) AS t");
        assert_eq!(ms("#START\n WHERE\n  EXISTS\n   #SUBQUERY\n    SELECT\n     '1\n    FROM\n     't"), "WHERE EXISTS (\n    SELECT 1\n    FROM t\n)");
        assert_eq!(ms("#START\n WHERE\n  IN\n   'id\n   #SUBQUERY\n    SELECT\n     'id\n    FROM\n     't"), "WHERE id IN (\n    SELECT id\n    FROM t\n)");
        assert_eq!(ms("#START\n WHERE\n  >\n   'x\n   #SUBQUERY\n    SELECT\n     '1"), "WHERE x > (\n    SELECT 1\n)");
        assert_eq!(ms("#START\n WITH\n  =a\n   SELECT\n    '1\n  =b\n   SELECT\n    '2\n SELECT\n  *\n FROM\n  'a"), "WITH a AS (\n    SELECT 1\n),\nb AS (\n    SELECT 2\n)\nSELECT *\nFROM a");
        assert_eq!(ms("#START\n CREATE VIEW\n  'v\n  AS\n   #SUBQUERY\n    SELECT\n     '1"), "CREATE VIEW v AS\nSELECT 1");
    }

    #[test]
    fn changing_data() {
        assert_eq!(ms("#START\n INSERT INTO\n  't\n  ( , )\n   'a\n   'b\n VALUES\n  '1\n  '2"), "INSERT INTO t (a, b)\nVALUES (1, 2)");
        assert_eq!(ms("#START\n UPDATE\n  't\n SET\n  =\n   'a\n   '1\n WHERE\n  =\n   'id\n   '5"), "UPDATE t\nSET a = 1\nWHERE id = 5");
        assert_eq!(ms("#START\n CREATE TABLE\n  't\n  ( , )\n   'id\n    INT\n    NOT NULL\n   'name\n    VARCHAR\n     '50"), "CREATE TABLE t (id INT NOT NULL, name VARCHAR(50))");
    }

    #[test]
    fn unconnected_bubbles_do_not_run_and_order_follows_position() {
        let mut g = Graph::default();
        g.outline("SELECT\n '1\n#START\n SELECT\n  'a\n  'b");
        assert_eq!(g.statements(Dialect::SqlServer), ["SELECT a, b"]);
        let a = *g.nodes.iter().find(|(_, n)| n.word == "a").unwrap().0;
        g.nodes.get_mut(&a).unwrap().y += 100.0;
        assert_eq!(g.statements(Dialect::SqlServer), ["SELECT b, a"]);
    }

    #[test]
    fn loops_are_refused() {
        let mut g = Graph::default();
        let s = g.outline("SELECT\n SUM\n  'a")[0];
        let leaf = *g.nodes.keys().last().unwrap();
        assert!(!g.connect(s, leaf));
        assert!(!g.connect(s, s));
    }

    #[test]
    fn names_are_quoted_only_when_needed() {
        assert_eq!(quote_ident("Order Date", Dialect::SqlServer), "[Order Date]");
        assert_eq!(quote_ident("order", Dialect::SqlServer), "[order]");
        assert_eq!(quote_ident("Sales", Dialect::SqlServer), "Sales");
        assert_eq!(quote_ident("Sales", Dialect::Postgres), "\"Sales\"");
    }

    #[test]
    fn problems_are_reported() {
        let mut g = Graph::default();
        g.outline("#START\n WHERE\n  =\n   'a\n SELECT\n  *\n LIMIT\n  '5");
        let p: Vec<String> = g.problems(Dialect::SqlServer).into_iter().map(|p| p.1).collect();
        assert!(p.iter().any(|m| m.contains("SELECT must come before WHERE")), "{p:?}");
        assert!(p.iter().any(|m| m.contains("= needs 1 more branch")), "{p:?}");
        assert!(p.iter().any(|m| m.contains("LIMIT is not a SQL Server word")), "{p:?}");
    }

    #[test]
    fn every_catalogue_word_renders() {
        for it in catalogue::items() {
            let mut g = Graph::default();
            g.outline(&format!("#START\n {}\n  'a\n  'b\n  'c", it.name));
            let s = g.statements(Dialect::SqlServer).join("");
            let word = if it.name.starts_with('(') { "(" } else { it.name.as_str() };
            assert!(s.contains(word) && s.contains('a') && s.contains('c'), "{} gave {s}", it.name);
        }
    }
}
