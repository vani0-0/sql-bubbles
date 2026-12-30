//! Reads typed SQL and builds the bubbles for it.
//!
//! Every piece is rendered back to SQL and compared, token by token, with the source. When a
//! piece does not match, or the reader does not know it, it becomes one bubble holding the
//! original text. So the bubbles always mean exactly what was typed.
use crate::{
    catalogue::{self, Dialect, Style, items},
    sql::{Graph, Id, Node, infix_level},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Word,
    Quoted,
    Text,
    Number,
    Op,
    /// `GO` alone on its line (SQL Server tools only)
    Go,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
    /// Capitals for words; what two equal tokens have in common otherwise.
    pub up: String,
    same: String,
    line: usize,
}

const OPS: [&str; 22] = ["||=", "<>", "!=", ">=", "<=", "!<", "!>", "||", "::", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "->>", "->", "=>", ":=", ".."];
const PG_OPS: [&str; 14] = ["#>>", "#>", "@>", "<@", "@@", "!~*", "!~", "~*", "<<", ">>", "&&", "?|", "?&", "#-"];

pub fn tokens(src: &str, d: Dialect) -> Result<Vec<Token>, String> {
    let b = src.as_bytes();
    let ms = d == Dialect::SqlServer;
    let mut out: Vec<Token> = Vec::new();
    let (mut i, mut line) = (0, 1);
    let find = |from: usize, what: &str| src[from..].find(what).map(|k| from + k);
    let unclosed = |line: usize, what: &str| format!("Line {line}: this {what} is not closed yet.");
    while i < b.len() {
        let c = src[i..].chars().next().unwrap();
        let start = i;
        let rest = &src[i..];
        let first_line = line;
        if c.is_whitespace() {
            line += (c == '\n') as usize;
            i += c.len_utf8();
            continue;
        }
        if rest.starts_with("--") {
            i = find(i, "\n").unwrap_or(b.len());
            continue;
        }
        if rest.starts_with("/*") {
            let mut depth = 0;
            loop {
                if src[i..].starts_with("/*") {
                    (depth, i) = (depth + 1, i + 2);
                } else if src[i..].starts_with("*/") {
                    (depth, i) = (depth - 1, i + 2);
                    if depth == 0 {
                        break;
                    }
                } else {
                    let Some(c) = src[i..].chars().next() else { return Err(unclosed(first_line, "comment")) };
                    line += (c == '\n') as usize;
                    i += c.len_utf8();
                }
            }
            continue;
        }
        // Quoted things: 'text', N'text', "name", [name], $$body$$
        let prefix = matches!(c, 'N' | 'n' | 'E' | 'e' | 'B' | 'b' | 'X' | 'x' | 'U' | 'u') && b.get(i + 1) == Some(&b'\'');
        let dollar = (!ms && c == '$').then(|| rest[1..].find('$').map(|k| &rest[..k + 2])).flatten().filter(|t| t[1..t.len() - 1].chars().all(|c| c.is_alphanumeric() || c == '_'));
        let (kind, same) = if let Some(tag) = dollar {
            i = find(i + tag.len(), tag).ok_or_else(|| unclosed(first_line, "$ text"))? + tag.len();
            (Kind::Text, src[start..i].to_owned())
        } else if c == '\'' || prefix || c == '"' || c == '`' || (ms && c == '[') {
            let close = if c == '[' { b']' } else if prefix { b'\'' } else { b[i] };
            let escapes = !ms && matches!(c, 'E' | 'e');
            i += 1 + prefix as usize;
            loop {
                match b.get(i) {
                    None => return Err(unclosed(first_line, if close == b'\'' { "text" } else { "name" })),
                    Some(b'\\') if escapes => i += 2,
                    Some(x) if *x == close && b.get(i + 1) == Some(&close) => i += 2,
                    Some(x) if *x == close => break,
                    _ => i += 1,
                }
            }
            i += 1;
            if close == b'\'' {
                (Kind::Text, src[start..i].to_owned())
            } else {
                let name = &src[start + 1..i - 1];
                (Kind::Quoted, if ms { name.to_lowercase() } else { name.to_owned() })
            }
        } else if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(u8::is_ascii_digit) && !out.last().is_some_and(|t| t.end == i && matches!(t.kind, Kind::Word | Kind::Quoted))) {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'.' || (matches!(b[i], b'+' | b'-') && matches!(b[i - 1], b'e' | b'E') && !rest.starts_with("0x"))) {
                i += 1;
            }
            (Kind::Number, src[start..i].to_lowercase())
        } else if c.is_alphabetic() || c == '_' || (ms && matches!(c, '@' | '#')) || (c == '$' && b.get(i + 1).is_some_and(|x| x.is_ascii_alphanumeric())) {
            while let Some(c) = src[i..].chars().next().filter(|c| c.is_alphanumeric() || matches!(c, '_' | '$') || (ms && matches!(c, '@' | '#'))) {
                i += c.len_utf8();
            }
            (Kind::Word, src[start..i].to_lowercase())
        } else {
            let ops = (if ms { &[][..] } else { &PG_OPS[..] }).iter().chain(&OPS);
            i += ops.filter(|o| rest.starts_with(**o)).map(|o| o.len()).max().unwrap_or(c.len_utf8());
            (Kind::Op, src[start..i].to_owned())
        };
        line += src[start..i].matches('\n').count();
        let up = if kind == Kind::Word { src[start..i].to_uppercase() } else { src[start..i].to_owned() };
        out.push(Token { kind, start, end: i, up, same, line: first_line });
    }
    if ms {
        for k in 0..out.len() {
            let alone = (k == 0 || out[k - 1].line < out[k].line) && out.get(k + 1).is_none_or(|n| n.line > out[k].line);
            if alone && out[k].kind == Kind::Word && out[k].up == "GO" {
                out[k].kind = Kind::Go;
            }
        }
    }
    Ok(out)
}

/// Splits SQL text at its top-level semicolons.
pub fn split(src: &str, d: Dialect) -> Result<Vec<String>, String> {
    let t = tokens(src, d)?;
    let (mut out, mut from) = (Vec::new(), 0);
    for x in &t {
        if x.kind == Kind::Op && x.up == ";" {
            out.push(src[from..x.start].trim().to_owned());
            from = x.end;
        }
    }
    out.push(src[from..].trim().to_owned());
    // A piece with only comments has no tokens.
    out.retain(|s| tokens(s, d).is_ok_and(|t| !t.is_empty()));
    Ok(out)
}

/// Words that begin a statement.
const STARTERS: [&str; 45] = [
    "SELECT", "INSERT", "UPDATE", "DELETE", "MERGE", "CREATE", "ALTER", "DROP", "TRUNCATE", "DECLARE", "SET", "EXEC", "EXECUTE", "PRINT", "IF", "WHILE", "BEGIN", "USE", "WITH", "RETURN", "THROW", "RAISERROR",
    "COMMIT", "ROLLBACK", "SAVE", "GRANT", "REVOKE", "DENY", "BACKUP", "RESTORE", "DBCC", "BULK", "WAITFOR", "GOTO", "BREAK", "CONTINUE", "OPEN", "CLOSE", "DEALLOCATE", "EXPLAIN", "CALL", "REFRESH", "VACUUM", "ANALYZE", "KILL",
];
/// Words that end an expression.
const STOPS: [&str; 38] = [
    "FROM", "WHERE", "GROUP", "HAVING", "ORDER", "UNION", "EXCEPT", "INTERSECT", "JOIN", "INNER", "LEFT", "RIGHT", "FULL", "CROSS", "OUTER", "NATURAL", "ON", "VALUES", "LIMIT", "OFFSET", "FETCH", "WINDOW", "INTO",
    "RETURNING", "OUTPUT", "FOR", "OPTION", "WHEN", "THEN", "ELSE", "END", "USING", "QUALIFY", "AS", "ASC", "DESC", "PIVOT", "UNPIVOT",
];
const CONSTANTS: [&str; 9] = ["NULL", "DEFAULT", "TRUE", "FALSE", "CURRENT_TIMESTAMP", "CURRENT_USER", "SESSION_USER", "CURRENT_DATE", "SYSTEM_USER"];

/// How much of the text became structured bubbles.
#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub statements: usize,
    /// Statements kept whole as one text bubble.
    pub as_text: usize,
}

pub struct Parsed {
    pub graph: Graph,
    pub stats: Stats,
}

struct Parser<'a> {
    src: &'a str,
    t: &'a [Token],
    i: usize,
    d: Dialect,
    g: Graph,
    y: f32,
    /// Places where an optional AS was left out in the source; the bubbles always write it.
    implied_as: Vec<usize>,
}

fn find_item(name: &str, ok: impl Fn(Style) -> bool) -> Option<Node> {
    let make = |i: usize| Node { style: items()[i].style, cat: items()[i].cat, ..Graph::text(name) };
    if let Some(i) = catalogue::find(name).filter(|i| ok(items()[*i].style)) {
        return Some(make(i));
    }
    // A few names exist twice, such as LEFT (join side and function).
    catalogue::find_all(name).iter().copied().find(|i| ok(items()[*i].style)).map(make)
}

/// Turns SQL text into bubbles. Fails only when a quote or comment is still open.
pub fn parse(src: &str, d: Dialect) -> Result<Parsed, String> {
    let t = tokens(src, d)?;
    let mut out = Parsed { graph: Graph::default(), stats: Stats::default() };
    let (mut i, mut has_variables) = (0, false);
    while i < t.len() {
        if t[i].up == ";" {
            i += 1;
            continue;
        }
        if t[i].kind == Kind::Go {
            i += 1;
            // Only a batch with variables cares where it ends.
            if std::mem::take(&mut has_variables) && i < t.len() {
                let mut g = Graph::default();
                let s = g.add(Graph::word("#START"));
                g.add(Node { parent: Some(s), ..Graph::word("GO") });
                out.graph.absorb(g);
            }
            continue;
        }
        let mut p = Parser { src, t: &t, i, d, g: Graph::default(), y: 0.0, implied_as: Vec::new() };
        let start = p.add(Graph::word("#START"), None);
        let done = p.statement(start);
        let mut end = p.i;
        let good = done.is_some() && end > i && p.same(start, i, end);
        out.stats.statements += 1;
        if good {
            p.drop_brackets(start);
        } else {
            out.stats.as_text += 1;
            p.i = i;
            end = p.loose_end().max(i + 1);
            p.g = Graph::default();
            let start = p.add(Graph::word("#START"), None);
            p.add(Graph::text(&src[t[i].start..t[end - 1].end]), Some(start));
        }
        has_variables |= d == Dialect::SqlServer && t[i].up == "DECLARE";
        out.graph.absorb(p.g);
        i = end;
    }
    Ok(out)
}

impl Parser<'_> {
    // ------------------------------------------------------------ tokens

    fn up(&self, k: usize) -> &str {
        match self.t.get(self.i + k) {
            Some(t) if matches!(t.kind, Kind::Word | Kind::Op) => &t.up,
            _ => "",
        }
    }
    fn kind(&self, k: usize) -> Option<Kind> {
        self.t.get(self.i + k).map(|t| t.kind)
    }
    /// Are the next words exactly these?
    fn at(&self, words: &str) -> bool {
        words.split(' ').enumerate().all(|(k, w)| self.up(k) == w)
    }
    fn eat(&mut self, words: &str) -> bool {
        let yes = self.at(words);
        if yes {
            self.i += words.split(' ').count();
        }
        yes
    }
    fn slice(&self, from: usize, to: usize) -> &str {
        let to = to.min(self.t.len());
        if to > from { &self.src[self.t[from].start..self.t[to - 1].end] } else { "" }
    }
    fn at_end(&self) -> bool {
        self.kind(0).is_none_or(|k| k == Kind::Go) || matches!(self.up(0), ";" | ")")
    }
    fn is_starter(&self) -> bool {
        STARTERS.contains(&self.up(0)) && self.up(1) != "("
            || self.up(0) == "WITH" && self.up(2) == "AS"
            || matches!(self.up(0), "SELECT" | "EXEC" | "EXECUTE" | "RAISERROR" | "IF" | "WHILE" | "PRINT")
    }
    fn is_stop(&self) -> bool {
        // ROWS 2 PRECEDING and the like inside OVER ( … )
        let frame = matches!(self.up(0), "ROWS" | "RANGE" | "GROUPS") && (matches!(self.up(1), "BETWEEN" | "UNBOUNDED" | "CURRENT") || self.up(2) == "PRECEDING");
        frame || self.at_end() || self.up(0) == "," || (STOPS.contains(&self.up(0)) && !(matches!(self.up(0), "LEFT" | "RIGHT") && self.up(1) == "(")) || self.is_starter()
    }
    /// Skips one token, or a whole bracketed or CASE part.
    fn skip(&mut self) {
        let mut depth = 0;
        loop {
            match self.up(0) {
                "(" | "CASE" => depth += 1,
                ")" => depth -= 1,
                "END" if depth > 0 => depth -= 1,
                _ => {}
            }
            self.i += 1;
            if depth <= 0 || self.i >= self.t.len() {
                return;
            }
        }
    }
    /// Where a statement of unknown shape ends: at ; or GO, or before a line that starts a new one.
    fn loose_end(&mut self) -> usize {
        let from = self.i;
        while !self.at_end() || self.up(0) == ")" {
            let new_line = self.i > from && self.t[self.i].line > self.t[self.i - 1].line;
            if new_line && self.is_starter() && !matches!(self.up(0), "WITH" | "SET") {
                break;
            }
            self.skip();
        }
        let end = self.i;
        self.i = from;
        end
    }

    // ------------------------------------------------------------ building

    fn add(&mut self, n: Node, parent: Option<Id>) -> Id {
        self.y += 1.0;
        self.g.add(Node { parent, y: self.y, ..n })
    }
    fn adopt(&mut self, child: Id, parent: Id) {
        self.g.nodes.get_mut(&child).unwrap().parent = Some(parent);
    }
    fn space(&mut self, word: &str, parent: Option<Id>) -> Id {
        let n = Node { style: Style::Space, ..Graph::word(word) };
        self.add(n, parent)
    }
    fn raw(&mut self, from: usize, to: usize, parent: Option<Id>) -> Id {
        let n = Graph::text(self.slice(from, to));
        self.i = to;
        self.add(n, parent)
    }

    /// Does this bubble say the same as tokens `from..to`?
    fn same(&self, id: Id, from: usize, to: usize) -> bool {
        let Ok(made) = tokens(&self.g.render(id, self.d), self.d) else { return false };
        let mut made = made.iter().filter(|t| t.up != ";").map(|t| t.same.as_str());
        for k in from..to {
            if self.implied_as.contains(&k) && made.next() != Some("as") {
                return false;
            }
            if self.t[k].up != ";" && made.next() != Some(self.t[k].same.as_str()) {
                return false;
            }
        }
        made.next().is_none()
    }

    /// Builds one piece; when that fails or differs from the source, keeps the text instead.
    fn guarded(&mut self, parent: Id, build: impl FnOnce(&mut Self) -> Option<Id>) -> Option<Id> {
        let (from, next, implied) = (self.i, self.g.next, self.implied_as.len());
        if let Some(id) = build(self)
            && self.i > from
            && self.is_stop()
            && self.same(id, from, self.i)
        {
            self.adopt(id, parent);
            return Some(id);
        }
        self.g.nodes.retain(|k, _| *k <= next);
        self.implied_as.truncate(implied);
        self.i = from;
        while self.i == from || !self.is_stop() {
            if self.at_end() {
                break;
            }
            self.skip();
        }
        (self.i > from).then(|| self.raw(from, self.i, Some(parent)))
    }

    /// Removes brackets the generator writes by itself.
    fn drop_brackets(&mut self, start: Id) {
        let list = |g: &Graph| tokens(&g.render(start, self.d), self.d).map(|t| t.into_iter().map(|t| t.same).collect::<Vec<_>>()).ok();
        let want = list(&self.g);
        let ids: Vec<Id> = self.g.nodes.iter().filter(|(_, n)| n.word == "( )" && n.style == Style::Paren).map(|x| *x.0).take(300).collect();
        for id in ids {
            let mut g = self.g.clone();
            let Some((first, rest)) = g.children(id).split_first().map(|(a, b)| (*a, b.to_vec())) else { continue };
            let old = g.nodes.remove(&id).unwrap();
            let c = g.nodes.get_mut(&first).unwrap();
            if !c.alias.is_empty() {
                continue;
            }
            (c.parent, c.y, c.alias) = (old.parent, old.y, old.alias);
            for r in rest {
                g.nodes.get_mut(&r).unwrap().parent = Some(first);
            }
            if list(&g) == want {
                self.g = g;
            }
        }
    }

    // ------------------------------------------------------------ expressions

    fn expr(&mut self, min: u8) -> Option<Id> {
        let mut left = self.unary()?;
        loop {
            // Words of the operator, its style and its strength.
            let two = format!("{} {}", self.up(0), self.up(1));
            let (word, level) = if self.at("IS NOT DISTINCT FROM") || self.at("IS DISTINCT FROM") {
                (if self.up(1) == "NOT" { "IS NOT DISTINCT FROM" } else { "IS DISTINCT FROM" }.to_owned(), 4)
            } else if self.up(0) == "IS" {
                (if self.up(1) == "NOT" { format!("IS NOT {}", self.up(2)) } else { two }, 4)
            } else if self.up(0) == "NOT" && matches!(self.up(1), "LIKE" | "ILIKE" | "IN" | "BETWEEN") || two == "SIMILAR TO" {
                (two, 4)
            } else if matches!(self.up(0), "LIKE" | "ILIKE" | "IN" | "BETWEEN" | "AND" | "OR") || (self.kind(0) == Some(Kind::Op) && !matches!(self.up(0), "(" | ")" | "," | ";" | "." | "[" | "]" | ":")) {
                (self.up(0).to_owned(), infix_level(self.up(0)))
            } else {
                return Some(left);
            };
            if level < min {
                return Some(left);
            }
            let item = find_item(&word, |s| matches!(s, Style::Infix | Style::Postfix | Style::Between | Style::InList));
            if item.is_none() && self.kind(0) == Some(Kind::Word) {
                return None;
            }
            let n = item.unwrap_or_else(|| Node { style: Style::Infix, cat: 2, ..Graph::text(word.clone()) });
            self.i += if self.kind(0) == Some(Kind::Op) { 1 } else { word.split(' ').count() };
            match n.style {
                Style::Postfix => {
                    let id = self.add(n, None);
                    self.adopt(left, id);
                    left = id;
                }
                Style::Between => {
                    let low = self.expr(5)?;
                    if !self.eat("AND") {
                        return None;
                    }
                    let high = self.expr(5)?;
                    let id = self.add(n, None);
                    for k in [left, low, high] {
                        self.adopt(k, id);
                    }
                    left = id;
                }
                Style::InList => {
                    if !self.eat("(") {
                        return None;
                    }
                    let id = self.add(n, None);
                    self.adopt(left, id);
                    if self.at_query() { self.query(id)? } else { self.items(id)? }
                    if !self.eat(")") {
                        return None;
                    }
                    left = id;
                }
                _ => {
                    let right = if word == "::" { self.data_type()? } else { self.expr(level + 1)? };
                    let same = self.g.nodes[&left].word == word && self.g.nodes[&left].style == Style::Infix && level != 4 && word != "::" && self.g.children(left).len() > 1;
                    if same {
                        self.adopt(right, left);
                    } else {
                        let id = self.add(n, None);
                        self.adopt(left, id);
                        self.adopt(right, id);
                        left = id;
                    }
                }
            }
        }
    }

    fn unary(&mut self) -> Option<Id> {
        match self.up(0) {
            "NOT" if self.up(1) != "EXISTS" => {
                self.i += 1;
                let id = self.space("NOT", None);
                let k = self.expr(3)?;
                self.adopt(k, id);
                Some(id)
            }
            "-" | "+" if self.kind(1) == Some(Kind::Number) && self.t[self.i].end == self.t[self.i + 1].start => {
                let id = self.raw(self.i, self.i + 2, None);
                self.suffixes(id)
            }
            "-" | "+" | "~" => {
                let n = find_item(self.up(0), |s| s == Style::Infix).unwrap_or_else(|| Node { style: Style::Infix, cat: 2, ..Graph::text(self.up(0)) });
                self.i += 1;
                let k = self.expr(8)?;
                let id = self.add(n, None);
                self.adopt(k, id);
                Some(id)
            }
            _ => {
                let id = self.primary()?;
                self.suffixes(id)
            }
        }
    }

    fn at_query(&self) -> bool {
        matches!(self.up(0), "SELECT" | "WITH" | "VALUES")
    }

    /// A nested query, up to its closing bracket.
    fn query(&mut self, parent: Id) -> Option<()> {
        let q = self.add(Graph::word("#SUBQUERY"), Some(parent));
        self.clauses(q)
    }

    /// Comma-separated expressions, up to a closing bracket.
    fn items(&mut self, parent: Id) -> Option<()> {
        while self.up(0) != ")" {
            self.guarded(parent, |p| p.expr(1))?;
            if !self.eat(",") {
                break;
            }
        }
        Some(())
    }

    fn primary(&mut self) -> Option<Id> {
        match self.kind(0)? {
            Kind::Text | Kind::Number => return Some(self.raw(self.i, self.i + 1, None)),
            Kind::Go => return None,
            Kind::Op => {
                if self.eat("*") {
                    return Some(self.add(Graph::word("*"), None));
                }
                if !self.eat("(") {
                    return None;
                }
                if self.at_query() {
                    let id = self.add(Graph::word("( )"), None);
                    self.query(id)?;
                    return self.eat(")").then_some(id);
                }
                let from = self.i;
                if let Some(k) = (self.up(0) != ")").then(|| self.expr(1)).flatten()
                    && self.eat(")")
                {
                    let id = self.add(Graph::word("( )"), None);
                    self.adopt(k, id);
                    return Some(id);
                }
                self.i = from;
                let id = self.add(Graph::word("( , )"), None);
                self.items(id)?;
                return self.eat(")").then_some(id);
            }
            Kind::Word | Kind::Quoted => {}
        }
        let w = self.up(0).to_owned();
        match w.as_str() {
            "CASE" => return self.case(),
            "EXISTS" | "NOT" | "ANY" | "SOME" | "ALL" => {
                let word = if w == "NOT" { "NOT EXISTS" } else { &w };
                let n = Node { style: Style::Paren, cat: 2, ..Graph::text(word) };
                self.i += word.split(' ').count();
                if !self.eat("(") {
                    return None;
                }
                let id = self.add(n, None);
                if self.at_query() { self.query(id)? } else { self.items(id)? }
                return self.eat(")").then_some(id);
            }
            "INTERVAL" | "DATE" | "TIME" | "TIMESTAMP" if self.kind(1) == Some(Kind::Text) => {
                self.i += 1;
                let id = self.space(&w, None);
                self.raw(self.i, self.i + 1, Some(id));
                return Some(id);
            }
            _ => {}
        }
        // A name: one or more parts with dots.
        let from = self.i;
        self.i += 1;
        while matches!(self.up(0), "." | "..") {
            self.i += 1;
            if !matches!(self.kind(0), Some(Kind::Word | Kind::Quoted)) && self.up(0) != "*" {
                return None;
            }
            self.i += 1;
        }
        let single = self.i == from + 1;
        if self.up(0) != "(" {
            if single && !w.is_empty() {
                if CONSTANTS.contains(&w.as_str()) {
                    return Some(self.space(&w, None));
                }
                if catalogue::is_reserved(&w, self.d) && !w.starts_with('@') {
                    return None;
                }
            }
            return Some(self.raw(from, self.i, None));
        }
        // A call.
        let n = if single && !w.is_empty() { find_item(&w, |s| matches!(s, Style::Func | Style::FuncAs | Style::FuncFrom | Style::Type)) } else { None };
        let n = n.unwrap_or_else(|| Node { style: Style::Func, ..Graph::text(self.slice(from, self.i)) });
        self.i += 1;
        let (word, style) = (n.word.clone(), n.style);
        let id = self.add(n, None);
        match style {
            Style::FuncAs => {
                self.guarded_until_as(id)?;
                if !self.eat("AS") {
                    return None;
                }
                let t = self.data_type()?;
                self.adopt(t, id);
            }
            Style::FuncFrom => {
                self.guarded(id, |p| p.expr(1))?;
                if !self.eat("FROM") {
                    return None;
                }
                self.guarded(id, |p| p.expr(1))?;
            }
            _ if word == "COUNT" && self.at("* )") => self.i += 1,
            _ => {
                if matches!(self.up(0), "DISTINCT" | "ALL") {
                    let lead = Graph::word(self.up(0));
                    self.i += 1;
                    self.add(lead, Some(id));
                }
                self.items(id)?;
            }
        }
        self.eat(")").then_some(id)
    }

    fn guarded_until_as(&mut self, parent: Id) -> Option<Id> {
        self.guarded(parent, |p| p.expr(1))
    }

    fn case(&mut self) -> Option<Id> {
        self.i += 1;
        let id = self.add(Graph::word("CASE"), None);
        if self.up(0) != "WHEN" {
            self.guarded(id, |p| p.expr(1))?;
        }
        while self.eat("WHEN") {
            let when = self.add(Graph::word("WHEN"), Some(id));
            self.guarded(when, |p| p.expr(1))?;
            if !self.eat("THEN") {
                return None;
            }
            self.guarded(when, |p| p.expr(1))?;
        }
        if self.eat("ELSE") {
            let e = self.add(Graph::word("ELSE"), Some(id));
            self.guarded(e, |p| p.expr(1))?;
        }
        self.eat("END").then_some(id)
    }

    /// Words that follow a value: OVER (…), AT TIME ZONE …, COLLATE …
    fn suffixes(&mut self, id: Id) -> Option<Id> {
        loop {
            if self.at("OVER (") || self.at("WITHIN GROUP (") || self.at("FILTER (") {
                let word = if self.up(0) == "WITHIN" { "WITHIN GROUP" } else { self.up(0) }.to_owned();
                self.i += word.split(' ').count() + 1;
                let o = self.add(Graph::word(&word), Some(id));
                self.window(o)?;
                if !self.eat(")") {
                    return None;
                }
            } else if self.up(0) == "OVER" && self.kind(1) == Some(Kind::Word) {
                self.i += 1;
                let o = self.space("OVER", Some(id));
                self.raw(self.i, self.i + 1, Some(o));
            } else if self.at("IGNORE NULLS") || self.at("RESPECT NULLS") {
                let word = format!("{} NULLS", self.up(0));
                self.i += 2;
                self.space(&word, Some(id));
            } else if self.eat("COLLATE") {
                let o = self.space("COLLATE", Some(id));
                self.raw(self.i, self.i + 1, Some(o));
            } else if self.eat("AT TIME ZONE") {
                let o = self.space("AT TIME ZONE", Some(id));
                let z = self.primary()?;
                self.adopt(z, o);
            } else if self.up(0) == "." && self.kind(1) == Some(Kind::Word) && self.up(2) == "(" {
                let word = format!(".{}", self.slice(self.i + 1, self.i + 2));
                self.i += 3;
                let o = self.add(Node { style: Style::Method, cat: 10, ..Graph::text(word) }, Some(id));
                self.items(o)?;
                if !self.eat(")") {
                    return None;
                }
            } else {
                return Some(id);
            }
        }
    }

    /// What goes inside OVER ( … ).
    fn window(&mut self, parent: Id) -> Option<()> {
        while !self.at_end() {
            if self.eat("PARTITION BY") {
                let c = self.add(Graph::word("PARTITION BY"), Some(parent));
                self.items_until_stop(c)?;
            } else if self.at("ORDER BY") {
                self.order_by(parent)?;
            } else if self.eat("WHERE") {
                let c = self.add(Graph::word("WHERE"), Some(parent));
                self.condition(c)?;
            } else if matches!(self.up(0), "ROWS" | "RANGE" | "GROUPS") {
                let unit = self.up(0).to_owned();
                self.i += 1;
                if self.eat("BETWEEN") {
                    let c = self.add(Node { style: Style::Between, cat: 4, ..Graph::text(format!("{unit} BETWEEN")) }, Some(parent));
                    self.bound(c)?;
                    if !self.eat("AND") {
                        return None;
                    }
                    self.bound(c)?;
                } else {
                    let c = self.space(&unit, Some(parent));
                    self.bound(c)?;
                }
            } else {
                return None;
            }
        }
        Some(())
    }

    fn bound(&mut self, parent: Id) -> Option<()> {
        for w in ["UNBOUNDED PRECEDING", "UNBOUNDED FOLLOWING", "CURRENT ROW"] {
            if self.eat(w) {
                self.space(w, Some(parent));
                return Some(());
            }
        }
        let v = self.primary()?;
        self.adopt(v, parent);
        let w = self.up(0).to_owned();
        if !matches!(w.as_str(), "PRECEDING" | "FOLLOWING") {
            return None;
        }
        self.i += 1;
        self.space(&w, Some(v));
        Some(())
    }

    fn data_type(&mut self) -> Option<Id> {
        // The longest known type name, such as TIMESTAMP WITH TIME ZONE.
        let words: Vec<&str> = (0..4).map(|k| self.up(k)).take_while(|w| w.starts_with(|c: char| c.is_alphabetic())).collect();
        let known = (1..=words.len()).rev().find_map(|n| find_item(&words[..n].join(" "), |s| s == Style::Type).map(|x| (n, x)));
        let id = match known {
            Some((n, node)) => {
                self.i += n;
                self.add(node, None)
            }
            None => {
                let from = self.i;
                self.i += 1;
                while self.up(0) == "." {
                    self.i += 2;
                }
                if !matches!(self.t.get(from)?.kind, Kind::Word | Kind::Quoted) || self.i > self.t.len() {
                    return None;
                }
                let n = Node { style: Style::Type, cat: 10, ..Graph::text(self.slice(from, self.i)) };
                self.add(n, None)
            }
        };
        if self.eat("(") {
            self.items(id)?;
            if !self.eat(")") {
                return None;
            }
        }
        Some(id)
    }

    // ------------------------------------------------------------ clauses

    fn items_until_stop(&mut self, parent: Id) -> Option<()> {
        loop {
            self.guarded(parent, |p| p.expr(1))?;
            if !self.eat(",") {
                return Some(());
            }
        }
    }

    /// A test under WHERE, HAVING or ON. Its ANDs become separate branches.
    fn condition(&mut self, parent: Id) -> Option<()> {
        let id = self.guarded(parent, |p| p.expr(1))?;
        if self.g.nodes[&id].word == "AND" && self.g.nodes[&id].style == Style::Infix {
            for k in self.g.children(id) {
                self.adopt(k, parent);
            }
            self.g.nodes.remove(&id);
        }
        Some(())
    }

    fn order_by(&mut self, parent: Id) -> Option<()> {
        self.i += 2;
        let c = self.add(Graph::word("ORDER BY"), Some(parent));
        loop {
            let id = self.guarded(c, |p| p.expr(1))?;
            for w in ["ASC", "DESC", "NULLS FIRST", "NULLS LAST"] {
                if self.eat(w) {
                    self.space(w, Some(id));
                }
            }
            if !self.eat(",") {
                return Some(());
            }
        }
    }

    /// Reads `AS name`, or a bare name where AS was left out.
    fn alias(&mut self, id: Id) -> Option<()> {
        let explicit = self.up(0) == "AS";
        let k = explicit as usize;
        let t = self.t.get(self.i + k)?.clone();
        match t.kind {
            Kind::Word | Kind::Quoted if explicit || t.kind == Kind::Quoted || !(self.is_stop() || catalogue::is_reserved(&t.up, self.d) || t.up == "TABLESAMPLE") => {
                let text = &self.src[t.start..t.end];
                let name = match t.kind {
                    Kind::Quoted => text[1..text.len() - 1].replace("]]", "]").replace("\"\"", "\""),
                    // PostgreSQL reads unquoted names as lower case.
                    _ if self.d == Dialect::Postgres => text.to_lowercase(),
                    _ => text.to_owned(),
                };
                if !explicit {
                    self.implied_as.push(self.i);
                }
                self.i += k + 1;
                if self.up(0) == "(" {
                    // AS t (a, b): the column names stay with the name.
                    let from = self.i - 1;
                    self.skip();
                    let a = self.space("AS", Some(id));
                    self.raw(from, self.i, Some(a));
                } else {
                    self.g.nodes.get_mut(&id).unwrap().alias = name;
                }
            }
            Kind::Text => {
                if !explicit {
                    self.implied_as.push(self.i);
                }
                self.i += k;
                let a = self.space("AS", Some(id));
                self.raw(self.i, self.i + 1, Some(a));
            }
            _ if explicit => return None,
            _ => {}
        }
        Some(())
    }

    /// One table in FROM or a join.
    fn table(&mut self) -> Option<Id> {
        let id = self.primary()?;
        if !self.at_end() {
            self.alias(id)?;
        }
        if self.at("WITH (") {
            self.i += 1;
            let w = self.add(Node { style: Style::Paren, ..Graph::word("WITH") }, Some(id));
            let from = self.i + 1;
            self.skip();
            let end = self.i;
            self.raw(from, end - 1, Some(w));
            self.i = end;
        }
        Some(id)
    }

    fn phrase(&mut self, word: &str, parent: Id) -> Option<Id> {
        self.eat(word).then(|| self.space(word, Some(parent)))
    }

    /// All clauses of one query or data change, as branches of `parent`.
    fn clauses(&mut self, parent: Id) -> Option<()> {
        let mut want_select = true;
        let from = self.i;
        while !self.at_end() && self.up(0) != "END" && self.up(0) != "ELSE" {
            let begin = self.i;
            let w = self.up(0).to_owned();
            if w == "(" && want_select {
                let id = self.primary()?;
                self.adopt(id, parent);
                want_select = false;
                continue;
            }
            // A second SELECT, UPDATE… without a separator is the next statement.
            if self.is_starter() && self.i > from && !(want_select && matches!(w.as_str(), "SELECT" | "WITH")) && !(w == "SET" && self.g.children(parent).len() == 1) {
                break;
            }
            match w.as_str() {
                "WITH" => {
                    self.i += 1;
                    let word = if self.eat("RECURSIVE") { "WITH RECURSIVE" } else { "WITH" };
                    let c = self.add(Graph::word(word), Some(parent));
                    loop {
                        let name = self.i;
                        self.i += 1;
                        if self.up(0) == "(" {
                            self.skip();
                        }
                        let n = Node { style: Style::Named, cat: 0, ..Graph::text(self.slice(name, self.i)) };
                        if !self.eat("AS (") {
                            return None;
                        }
                        let q = self.add(n, Some(c));
                        self.clauses(q)?;
                        if !self.eat(")") {
                            return None;
                        }
                        if !self.eat(",") {
                            break;
                        }
                    }
                }
                "SELECT" => {
                    want_select = false;
                    self.i += 1;
                    let c = self.add(Graph::word("SELECT"), Some(parent));
                    self.select_list(c)?;
                }
                "UNION" | "EXCEPT" | "INTERSECT" => {
                    let word = if self.up(1) == "ALL" { format!("{w} ALL") } else { w };
                    self.phrase(&word, parent)?;
                    want_select = true;
                }
                "FROM" | "USING" => {
                    self.i += 1;
                    let c = self.space(&w, Some(parent));
                    loop {
                        self.guarded(c, |p| p.table())?;
                        if !self.eat(",") {
                            break;
                        }
                        self.g.nodes.get_mut(&c).unwrap().style = Style::List;
                    }
                }
                "INNER" | "LEFT" | "RIGHT" | "FULL" | "CROSS" | "OUTER" | "NATURAL" | "JOIN" => {
                    let n = (0..4).find(|k| matches!(self.up(*k), "JOIN" | "APPLY"))? + 1;
                    let word = (0..n).map(|k| self.up(k)).collect::<Vec<_>>().join(" ");
                    self.i += n;
                    let c = self.space(&word, Some(parent));
                    self.guarded(c, |p| p.table())?;
                    if self.eat("ON") {
                        let on = self.add(Graph::word("ON"), Some(c));
                        self.condition(on)?;
                    } else if self.eat("USING (") {
                        let u = self.add(Node { style: Style::Tuple, ..Graph::word("USING") }, Some(c));
                        self.items(u)?;
                        if !self.eat(")") {
                            return None;
                        }
                    }
                }
                "WHERE" | "HAVING" | "ON" if self.up(1) != "CONFLICT" => {
                    self.i += 1;
                    let c = self.add(Graph::word(&w), Some(parent));
                    self.condition(c)?;
                }
                "GROUP" if self.eat("GROUP BY") => {
                    let c = self.add(Graph::word("GROUP BY"), Some(parent));
                    if self.eat("GROUPING SETS (") {
                        let s = self.add(Graph::word("GROUPING SETS"), Some(c));
                        self.items(s)?;
                        if !self.eat(")") {
                            return None;
                        }
                    } else {
                        self.items_until_stop(c)?;
                    }
                }
                "ORDER" if self.at("ORDER BY") => self.order_by(parent)?,
                "LIMIT" | "OFFSET" => {
                    self.i += 1;
                    let c = self.space(&w, Some(parent));
                    self.guarded_number(c)?;
                    for r in ["ROWS", "ROW"] {
                        self.phrase(r, c);
                    }
                }
                "FETCH" => {
                    let word = format!("FETCH {}", self.up(1));
                    let c = self.phrase(&word, parent)?;
                    self.guarded_number(c)?;
                    for r in ["ROWS ONLY", "ROW ONLY"] {
                        self.phrase(r, c);
                    }
                }
                "INSERT" | "INTO" | "UPDATE" | "DELETE" | "MERGE" => {
                    want_select = w == "INSERT";
                    let word = match w.as_str() {
                        "INSERT" if self.up(1) == "INTO" => "INSERT INTO",
                        "MERGE" if self.up(1) == "INTO" => "MERGE INTO",
                        "DELETE" if self.up(1) == "FROM" => "DELETE FROM",
                        _ => &w,
                    };
                    let c = self.phrase(word, parent)?;
                    let name = self.i;
                    self.i += 1;
                    while self.up(0) == "." {
                        self.i += 2;
                    }
                    let end = self.i;
                    let t = self.raw(name, end, Some(c));
                    if self.eat("(") {
                        let l = self.add(Graph::word("( , )"), Some(c));
                        self.items(l)?;
                        if !self.eat(")") {
                            return None;
                        }
                    } else if !self.at_end() {
                        self.alias(t)?;
                    }
                }
                "SET" => {
                    self.i += 1;
                    let c = self.add(Graph::word("SET"), Some(parent));
                    self.items_until_stop(c)?;
                }
                "VALUES" => {
                    self.i += 1;
                    want_select = false;
                    let c = self.add(Graph::word("VALUES"), Some(parent));
                    let mut rows = Vec::new();
                    while self.eat("(") {
                        let l = self.add(Graph::word("( , )"), Some(c));
                        rows.push(l);
                        self.items(l)?;
                        if !self.eat(")") {
                            return None;
                        }
                        if !self.eat(",") {
                            break;
                        }
                    }
                    if let [only] = rows[..] {
                        // A single row needs no bracket bubble.
                        for k in self.g.children(only) {
                            self.adopt(k, c);
                        }
                        self.g.nodes.remove(&only);
                    }
                }
                "RETURNING" | "OUTPUT" => {
                    self.i += 1;
                    let c = self.add(Graph::word(&w), Some(parent));
                    self.select_items(c)?;
                }
                _ => {
                    // WHEN MATCHED…, OPTION (…), FOR JSON…: kept as text up to the next clause.
                    let stops = ["WHEN", "OPTION", "FOR", "ORDER", "UNION", "WHERE", "RETURNING", "OUTPUT", "FROM", "JOIN", "LEFT", "INNER"];
                    while self.i == begin || !(self.at_end() || stops.contains(&self.up(0)) && self.up(1) != "UPDATE" || w != "WHEN" && self.is_starter()) {
                        self.skip();
                    }
                    let end = self.i;
                    self.raw(begin, end, Some(parent));
                }
            }
            if self.i == begin {
                return None;
            }
        }
        (self.i > from).then_some(())
    }

    fn guarded_number(&mut self, parent: Id) -> Option<()> {
        let v = self.primary()?;
        self.adopt(v, parent);
        Some(())
    }

    fn select_list(&mut self, c: Id) -> Option<()> {
        for w in ["DISTINCT", "ALL"] {
            if self.at(w) && !self.at("DISTINCT ON") {
                self.i += 1;
                self.add(Graph::word(w), Some(c));
            }
        }
        if self.up(0) == "TOP" && self.d == Dialect::SqlServer {
            self.i += 1;
            let t = self.add(Graph::word("TOP"), Some(c));
            self.guarded_number(t)?;
            self.phrase("PERCENT", t);
            self.phrase("WITH TIES", t);
        }
        self.select_items(c)
    }

    fn select_items(&mut self, c: Id) -> Option<()> {
        loop {
            self.guarded(c, |p| {
                let id = p.expr(1)?;
                if !p.at_end() && p.up(0) != "," {
                    p.alias(id)?;
                }
                Some(id)
            })?;
            if !self.eat(",") {
                return Some(());
            }
        }
    }

    // ------------------------------------------------------------ statements

    /// One statement of any kind. `None` means the caller keeps the text as it is.
    fn statement(&mut self, parent: Id) -> Option<()> {
        let w = self.up(0).to_owned();
        match w.as_str() {
            "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "VALUES" | "(" => self.clauses(parent),
            "EXPLAIN" => {
                self.i += 1;
                let word = if self.eat("ANALYZE") { "EXPLAIN ANALYZE" } else { "EXPLAIN" };
                self.space(word, Some(parent));
                self.clauses(parent)
            }
            "DECLARE" if self.d == Dialect::SqlServer && self.up(1).starts_with('@') => {
                self.i += 1;
                let c = self.add(Graph::word("DECLARE"), Some(parent));
                loop {
                    self.guarded(c, |p| p.variable())?;
                    if !self.eat(",") {
                        return Some(());
                    }
                }
            }
            "SET" if self.up(1).starts_with('@') => {
                self.i += 1;
                let c = self.add(Graph::word("SET"), Some(parent));
                self.items_until_stop(c)
            }
            "PRINT" | "RETURN" => {
                self.i += 1;
                let c = self.space(&w, Some(parent));
                if !self.at_end() && !self.is_starter() && self.up(0) != "END" {
                    self.guarded(c, |p| p.expr(1))?;
                }
                Some(())
            }
            "IF" | "WHILE" if self.d == Dialect::SqlServer => {
                self.i += 1;
                let c = self.space(&w, Some(parent));
                self.guarded(c, |p| p.expr(1))?;
                self.nested(c)?;
                let semi = self.up(0) == ";" && self.up(1) == "ELSE";
                self.i += semi as usize;
                if w == "IF" && self.eat("ELSE") {
                    let e = self.space("ELSE", Some(c));
                    self.nested(e)?;
                }
                Some(())
            }
            "BEGIN" if self.d == Dialect::SqlServer && !self.up(1).starts_with("TRAN") && !matches!(self.up(1), "DISTRIBUTED" | "DIALOG" | "CONVERSATION") => {
                loop {
                    let word = if matches!(self.up(1), "TRY" | "CATCH") { format!("BEGIN {}", self.up(1)) } else { "BEGIN".into() };
                    self.eat(&word);
                    let c = self.add(Graph::word(&word), Some(parent));
                    self.block(c)?;
                    if !self.eat(&word.replace("BEGIN", "END")) {
                        return None;
                    }
                    if word != "BEGIN TRY" {
                        return Some(());
                    }
                    self.eat(";");
                    if !self.at("BEGIN CATCH") {
                        return None;
                    }
                }
            }
            "EXEC" | "EXECUTE" => {
                let end = self.loose_end();
                self.i += 1;
                let c = self.space(&w, Some(parent));
                let from = self.i;
                self.i += 1;
                while self.up(0) == "." && self.i < end {
                    self.i += 2;
                }
                if self.up(0) == "=" || self.t.get(from).is_some_and(|t| t.up == "(") {
                    self.i = end;
                }
                let name = self.i.min(end);
                self.raw(from, name, Some(c));
                if end > name {
                    self.raw(name, end, Some(c));
                }
                Some(())
            }
            "CREATE" | "ALTER" => self.create(parent),
            _ => self.generic(parent),
        }
    }

    /// The statement under IF, ELSE or WHILE.
    fn nested(&mut self, parent: Id) -> Option<()> {
        let s = self.add(Graph::word("#STATEMENT"), Some(parent));
        self.statement(s)
    }

    /// Statements up to END, or to the end of the batch.
    fn block(&mut self, parent: Id) -> Option<()> {
        loop {
            while self.eat(";") {}
            if self.at_end() || self.up(0) == "END" {
                return Some(());
            }
            let from = self.i;
            let (next, implied) = (self.g.next, self.implied_as.len());
            let s = self.add(Graph::word("#STATEMENT"), Some(parent));
            if self.statement(s).is_none() || !self.same(s, from, self.i) {
                // Only this statement stays as text; its neighbours keep their bubbles.
                self.g.nodes.retain(|k, _| *k <= next);
                self.implied_as.truncate(implied);
                self.i = from;
                if matches!(self.up(0), "IF" | "WHILE" | "BEGIN") {
                    return None;
                }
                let mut end = self.loose_end();
                if let Some(k) = (from..end).find(|k| self.t[*k].up == "END" && self.t[*k].kind == Kind::Word && !self.slice(from, *k).to_uppercase().contains("CASE")) {
                    end = k;
                }
                let s = self.add(Graph::word("#STATEMENT"), Some(parent));
                self.raw(from, end, Some(s));
            }
            if self.i == from {
                return None;
            }
        }
    }

    /// `@x INT = 5`
    fn variable(&mut self) -> Option<Id> {
        let v = self.raw(self.i, self.i + 1, None);
        self.eat("AS");
        if self.at("TABLE (") {
            self.i += 1;
            self.space("TABLE", Some(v));
            self.columns(v)?;
            return Some(v);
        }
        let t = self.data_type()?;
        self.adopt(t, v);
        if self.eat("=") {
            let e = self.expr(1)?;
            let id = self.add(Graph::word("="), None);
            self.adopt(v, id);
            self.adopt(e, id);
            return Some(id);
        }
        Some(v)
    }

    /// `(id INT NOT NULL, …)`
    fn columns(&mut self, parent: Id) -> Option<()> {
        if !self.eat("(") {
            return None;
        }
        let l = self.add(Graph::word("( , )"), Some(parent));
        while self.up(0) != ")" {
            self.guarded_column(l)?;
            if !self.eat(",") {
                break;
            }
        }
        self.eat(")").then_some(())
    }

    fn guarded_column(&mut self, parent: Id) -> Option<()> {
        // ON DELETE and similar words are stops elsewhere, so the end is found first.
        let (from, next) = (self.i, self.g.next);
        while !self.at_end() && self.up(0) != "," {
            self.skip();
        }
        let end = self.i;
        self.i = from;
        let made = self.column(end);
        if let Some(id) = made
            && self.i == end
            && self.same(id, from, end)
        {
            self.adopt(id, parent);
        } else {
            self.g.nodes.retain(|k, _| *k <= next);
            self.raw(from, end, Some(parent));
        }
        Some(())
    }

    fn column(&mut self, end: usize) -> Option<Id> {
        let rule = matches!(self.up(0), "CONSTRAINT" | "PRIMARY" | "FOREIGN" | "UNIQUE" | "CHECK");
        let id = if rule {
            let word = if matches!(self.up(0), "PRIMARY" | "FOREIGN") { format!("{} KEY", self.up(0)) } else { self.up(0).to_owned() };
            self.eat(&word);
            self.space(&word, None)
        } else {
            let id = self.raw(self.i, self.i + 1, None);
            let t = self.data_type()?;
            self.adopt(t, id);
            id
        };
        while self.i < end {
            let simple = ["NOT NULL", "NULL", "PRIMARY KEY", "FOREIGN KEY", "UNIQUE", "ON DELETE CASCADE", "ON UPDATE CASCADE", "CONSTRAINT", "REFERENCES", "CLUSTERED", "NONCLUSTERED"];
            if let Some(w) = simple.iter().find(|w| self.at(w)) {
                self.phrase(w, id);
            } else if self.eat("DEFAULT") {
                let d = self.space("DEFAULT", Some(id));
                let v = self.primary()?;
                self.adopt(v, d);
            } else if self.eat("CHECK (") {
                let c = self.add(Graph::word("CHECK"), Some(id));
                self.guarded(c, |p| p.expr(1))?;
                if !self.eat(")") {
                    return None;
                }
            } else if self.eat("IDENTITY") {
                if self.eat("(") {
                    let c = self.add(Graph::word("IDENTITY"), Some(id));
                    self.items(c)?;
                    if !self.eat(")") {
                        return None;
                    }
                } else {
                    self.space("IDENTITY", Some(id));
                }
            } else if self.eat("(") {
                let l = self.add(Graph::word("( , )"), Some(id));
                self.items(l)?;
                if !self.eat(")") {
                    return None;
                }
            } else if matches!(self.kind(0)?, Kind::Word | Kind::Quoted) {
                let from = self.i;
                self.i += 1;
                while self.up(0) == "." {
                    self.i += 2;
                }
                let to = self.i;
                self.raw(from, to, Some(id));
            } else {
                return None;
            }
        }
        Some(id)
    }

    /// The longest run of words from here that the catalogue knows.
    fn longest(&self) -> Option<(usize, String)> {
        let words: Vec<&str> = (0..6).map(|k| self.up(k)).take_while(|w| w.starts_with(|c: char| c.is_alphabetic())).collect();
        (1..=words.len()).rev().map(|n| (n, words[..n].join(" "))).find(|(_, w)| catalogue::find(w).is_some())
    }

    fn create(&mut self, parent: Id) -> Option<()> {
        let (n, word) = self.longest()?;
        let last = word.rsplit(' ').next()?.to_owned();
        let body = matches!(last.as_str(), "VIEW" | "PROCEDURE" | "TRIGGER") || (word.ends_with("FUNCTION") && word != "CREATE PARTITION FUNCTION" && word != "ALTER PARTITION FUNCTION" && self.d == Dialect::SqlServer);
        if !body && word != "CREATE TABLE" {
            return self.generic(parent);
        }
        self.i += n;
        let c = self.space(&word, Some(parent));
        if self.eat("IF NOT EXISTS") {
            self.space("IF NOT EXISTS", Some(c));
        }
        let from = self.i;
        self.i += 1;
        while self.up(0) == "." {
            self.i += 2;
        }
        let to = self.i;
        self.raw(from, to, Some(c));
        if word == "CREATE TABLE" {
            if self.up(0) == "(" {
                self.columns(c)?;
            }
            let from = self.i;
            let end = self.loose_end();
            if end > from {
                self.raw(from, end, Some(c));
            }
            return Some(());
        }
        // Options and parameters, up to the AS that begins the body.
        let from = self.i;
        while self.up(0) != "AS" {
            if self.at_end() {
                return None;
            }
            self.skip();
        }
        let to = self.i;
        if to > from {
            self.raw(from, to, Some(c));
        }
        self.i = to + 1;
        let a = self.space("AS", Some(c));
        if last == "VIEW" { self.query(a) } else { self.block(a) }
    }

    /// Any other statement: its known words as bubbles, everything else as text.
    fn generic(&mut self, parent: Id) -> Option<()> {
        let end = self.loose_end();
        let (n, word) = self.longest()?;
        self.i += n;
        let c = self.space(&word, Some(parent));
        let listy = {
            let from = self.i;
            let mut found = false;
            while self.i < end {
                found |= self.kind(0) == Some(Kind::Op) && !matches!(self.up(0), "(" | "." | "*");
                self.skip();
            }
            self.i = from;
            found
        };
        if listy {
            self.raw(self.i, end, Some(c));
            return Some(());
        }
        while self.i < end {
            let from = self.i;
            if self.up(0) == "(" {
                self.skip();
                let to = self.i;
                self.raw(from, to, Some(c));
                continue;
            }
            // A word counts as a keyword only when it is reserved or typed in capitals.
            if let Some((n, w)) = self.longest().filter(|(n, w)| from + n <= end && (self.slice(from, from + n) == w || (0..*n).all(|k| catalogue::is_reserved(self.up(k), self.d)))) {
                self.i += n;
                self.space(&w, Some(c));
                continue;
            }
            self.i += 1;
            while matches!(self.up(0), "." | "..") {
                self.i += 2;
            }
            let to = self.i.min(end);
            self.raw(from, to, Some(c));
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round(src: &str, d: Dialect) -> (Vec<String>, Stats, Graph) {
        let p = parse(src, d).unwrap();
        (p.graph.statements(d), p.stats, p.graph)
    }
    fn norm(s: &str, d: Dialect) -> Vec<String> {
        tokens(s, d).unwrap().into_iter().filter(|t| t.up != ";" && t.kind != Kind::Go).map(|t| t.same).collect()
    }
    /// Structured (no text fallback), and says the same.
    fn good(src: &str, d: Dialect) -> Graph {
        let (out, stats, g) = round(src, d);
        assert_eq!(stats.as_text, 0, "kept as text: {src}\n{out:#?}");
        let made: Vec<String> = norm(&out.join(";\n"), d).into_iter().filter(|w| w != "go").collect();
        assert_eq!(made, norm(src, d));
        g
    }
    fn words(g: &Graph) -> Vec<&str> {
        g.nodes.values().map(|n| n.word.as_str()).collect()
    }

    #[test]
    fn reads_everyday_queries() {
        let ms = Dialect::SqlServer;
        let g = good(
            "select top 5 with ties c.FirstName as [First Name], count(*) AS n, sum(o.Sales) over (partition by o.ProductID order by o.OrderDate desc rows between 2 preceding and current row) AS s
             from Sales.Orders AS o left join Sales.Customers AS c on c.CustomerID = o.CustomerID and c.Score > 1
             where (o.Sales > 10 or o.Sales is null) and o.Status not in ('a', N'b') and o.D between '2025-01-01' and '2025-12-31'
             group by c.FirstName having count(*) > 1 order by n desc, 1",
            ms,
        );
        for w in ["TOP", "OVER", "ROWS BETWEEN", "LEFT JOIN", "NOT IN", "BETWEEN", "OR", "GROUP BY"] {
            assert!(words(&g).contains(&w), "{w}");
        }
        assert!(!words(&g).contains(&"( )"), "brackets the generator adds itself are not bubbles");
        assert!(g.nodes.values().any(|n| n.alias == "First Name"));
    }

    #[test]
    fn precedence_survives() {
        for q in ["SELECT (a + b) * c - d / (e - f)", "SELECT a - (b - c) - d", "SELECT -(a + b), -5, NOT_A_KEYWORD(1)", "SELECT 1 WHERE NOT (a = 1 AND b = 2) OR c = 3", "SELECT 1 WHERE a = 1 OR b = 2 AND c = 3"] {
            good(q, Dialect::SqlServer);
        }
    }

    #[test]
    fn missing_as_is_written_out() {
        let (out, ..) = round("SELECT c.Name n FROM t c", Dialect::SqlServer);
        assert_eq!(out, ["SELECT c.Name AS n\nFROM t AS c"]);
    }

    #[test]
    fn reads_postgres() {
        let pg = Dialect::Postgres;
        let g = good("SELECT DISTINCT a::numeric(10, 2) AS x, j ->> 'k' AS y, EXTRACT(year FROM d) FROM \"My Table\" AS t WHERE name ILIKE 'a%' AND ts > now() - INTERVAL '1 day' ORDER BY x NULLS LAST LIMIT 5 OFFSET 2", pg);
        assert!(words(&g).contains(&"ILIKE") && words(&g).contains(&"LIMIT"));
        // Unquoted names are lower case in PostgreSQL, so they must not gain quotes.
        assert_eq!(round("SELECT 1 AS Total", pg).0, ["SELECT 1 AS total"]);
        assert_eq!(round("SELECT 1 AS \"Total\"", pg).0, ["SELECT 1 AS \"Total\""]);
    }

    #[test]
    fn scripts_variables_and_blocks() {
        let ms = Dialect::SqlServer;
        let g = good("DECLARE @x INT = 5, @y DATE\nSET @x = @x + 1\nSELECT @x AS x\nGO\nSELECT 2", ms);
        assert_eq!(Graph::batches(g.statements(ms), ms), ["DECLARE @x INT = 5, @y DATE\n;\nSET @x = @x + 1\n;\nSELECT @x AS x", "SELECT 2"]);
        let g = good("CREATE PROCEDURE p @c INT = 1 AS BEGIN BEGIN TRY IF EXISTS (SELECT 1 FROM t WHERE a IS NULL) BEGIN UPDATE t SET a = 0 WHERE a IS NULL; END ELSE PRINT 'none'; SELECT 1 / 0; END TRY BEGIN CATCH PRINT ERROR_MESSAGE(); END CATCH END", ms);
        for w in ["CREATE PROCEDURE", "BEGIN TRY", "BEGIN CATCH", "IF", "ELSE", "UPDATE"] {
            assert!(words(&g).contains(&w), "{w}: {:?}", words(&g));
        }
    }

    #[test]
    fn changes_and_ctes() {
        let ms = Dialect::SqlServer;
        good("INSERT INTO t (a, b) VALUES (1, 'x'), (2, 'y')", ms);
        good("INSERT INTO t (a) SELECT a FROM u UNION ALL SELECT b FROM v", ms);
        good("WITH a AS (SELECT 1 AS n), b (m) AS (SELECT n FROM a) SELECT * FROM a, b WHERE n = (SELECT MAX(m) FROM b)", ms);
        good("CREATE TABLE dbo.t (id INT IDENTITY(1, 1) PRIMARY KEY, name NVARCHAR(50) NOT NULL DEFAULT 'x', CONSTRAINT ck CHECK (id > 0))", ms);
        let (out, ..) = round("MERGE INTO t USING s ON t.id = s.id WHEN MATCHED THEN UPDATE SET t.a = s.a WHEN NOT MATCHED THEN INSERT (id) VALUES (s.id);", ms);
        assert!(out[0].ends_with(';'), "{out:?}");
    }

    #[test]
    fn unknown_or_half_typed_sql_is_never_changed() {
        for q in ["SELECT FROM WHERE", "SELECT a b c d FROM", "FROBNICATE the, (database) = 5", "SELECT * FROM t PIVOT (SUM(a) FOR b IN ([x], [y])) p", "SELECT - -5", "SELECT (", ")", "SELECT a,, b", "CASE", "WITH", "SELECT 1 +"] {
            for d in [Dialect::SqlServer, Dialect::Postgres] {
                let (out, ..) = round(q, d);
                let strip = |v: Vec<String>| v.into_iter().filter(|w| w != "as").collect::<Vec<_>>();
                assert_eq!(strip(norm(&out.join("\n;\n"), d)), strip(norm(q, d)), "{q}");
            }
        }
        assert!(parse("SELECT 'open", Dialect::SqlServer).is_err_and(|e| e.contains("Line 1")));
        assert_eq!(split("SELECT ';'; -- a;b\nSELECT 2;", Dialect::Postgres).unwrap(), ["SELECT ';'", "-- a;b\nSELECT 2"]);
    }

    /// Set BUBBLES_SQL to a folder of .sql files to check the reader on them.
    #[test]
    #[ignore]
    fn reads_real_scripts() {
        let mut stack = vec![std::path::PathBuf::from(std::env::var("BUBBLES_SQL").expect("BUBBLES_SQL is set"))];
        let (mut total, mut text, mut files, mut raw) = (0, 0, 0, 0);
        while let Some(p) = stack.pop() {
            if p.is_dir() {
                stack.extend(std::fs::read_dir(p).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if p.extension().is_none_or(|e| e != "sql") || p.to_string_lossy().contains("mysql") {
                continue;
            }
            let d = if p.to_string_lossy().contains("postgres") { Dialect::Postgres } else { Dialect::SqlServer };
            let src = String::from_utf8_lossy(&std::fs::read(&p).unwrap()).trim_start_matches('\u{feff}').to_owned();
            let t = std::time::Instant::now();
            if let Err(e) = parse(&src, d) {
                // Broken in the file itself; the server rejects it too.
                assert!(e.contains("comment"), "{}: {e}", p.display());
                println!("UNREADABLE {}: {e}", p.display());
                continue;
            }
            let (out, stats, g) = round(&src, d);
            let ms = t.elapsed().as_millis();
            // Compare everything except the AS words that were left out in the source.
            let strip = |s: &str| norm(s, d).into_iter().filter(|w| w != "as" && w != "go").collect::<Vec<_>>();
            assert_eq!(strip(&out.join("\n;\n")), strip(&src), "{}", p.display());
            files += 1;
            total += stats.statements;
            text += stats.as_text;
            let long: Vec<&str> = g.nodes.values().filter(|n| n.style == Style::Text && n.word.contains(' ') && !n.word.starts_with(['\'', '[', 'N'])).map(|n| n.word.as_str()).collect();
            raw += long.len();
            println!("{:50} {:4} statements, {:3} as text, {:4} text pieces, {ms} ms", p.file_name().unwrap().to_string_lossy(), stats.statements, stats.as_text, long.len());
            for l in long.iter().take(4) {
                println!("      {}", l.replace(['\n', '\t'], " ").chars().take(130).collect::<String>());
            }
        }
        println!("TOTAL {files} files, {total} statements, {text} as text, {raw} text pieces");
        assert!(files > 0);
    }
}
