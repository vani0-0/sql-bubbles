//! Execution plans: reads what SQL Server (XML) and PostgreSQL (JSON) report into one shape.
use serde_json::Value;

use crate::catalogue::Dialect;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Group {
    Result,
    Read,
    Join,
    Sort,
    Summarise,
    Change,
    Other,
}

#[derive(Clone, Debug)]
pub struct Step {
    pub name: String,
    pub group: Group,
    /// The table or index it works on.
    pub object: String,
    /// Share of the statement's estimated work, 0 to 1.
    pub share: f64,
    /// Rows over all executions.
    pub est_rows: f64,
    pub rows: Option<f64>,
    /// Milliseconds including the steps that feed it.
    pub ms: Option<f64>,
    pub details: Vec<(String, String)>,
    pub warnings: Vec<String>,
    pub kids: Vec<usize>,
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub sql: String,
    /// `steps[0]` is the statement itself.
    pub steps: Vec<Step>,
    pub ms: Option<f64>,
    /// Indexes the server says it would have liked.
    pub ideas: Vec<String>,
}

fn group(op: &str) -> Group {
    let o = op.to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| o.contains(w));
    if has(&["insert", "update", "delete", "modifytable", "merge into"]) && !has(&["scan", "seek"]) {
        Group::Change
    } else if has(&["join", "nested loop", "hash match", "append", "concatenation", "setop"]) && !has(&["aggregate"]) {
        Group::Join
    } else if has(&["aggregate", "group", "distinct", "unique"]) {
        Group::Summarise
    } else if has(&["scan", "seek", "lookup"]) {
        Group::Read
    } else if has(&["sort", "top", "limit"]) {
        Group::Sort
    } else {
        Group::Other
    }
}

/// What a step does, in plain words.
pub fn explain(op: &str) -> &'static str {
    const TEXT: [(&str, &str); 56] = [
        ("Clustered Index Scan", "Reads the whole table from start to end. Fine for small tables. On big ones, an index on the filtered column can avoid it."),
        ("Clustered Index Seek", "Jumps straight to the matching rows using the table's main index. Fast."),
        ("Index Seek", "Jumps straight to the matching rows using an index. Fast."),
        ("Index Only Scan", "Finds the rows in an index and does not need the table at all. Fast."),
        ("Bitmap Index Scan", "Collects the places of all matching rows from an index, to be read together next."),
        ("Bitmap Heap Scan", "Reads the table pages that the index pointed to."),
        ("Columnstore Index Scan", "Reads only the needed columns from a column-based index. Good for totals over many rows."),
        ("Index Scan", "Reads through an index. In PostgreSQL this usually jumps to the matching rows; in SQL Server it reads the whole index."),
        ("Table Scan", "Reads the whole table. The table has no clustered index, so there is no shortcut."),
        ("Seq Scan", "Reads the whole table from start to end. Fine for small tables or when most rows are needed."),
        ("Tid Scan", "Reads rows by their physical address."),
        ("Constant Scan", "Makes rows out of fixed values, without reading a table."),
        ("CTE Scan", "Reads the result of a WITH query."),
        ("Function Scan", "Reads the rows that a function returns."),
        ("Values Scan", "Reads rows written directly in the query with VALUES."),
        ("Subquery Scan", "Reads the result of a subquery."),
        ("WorkTable Scan", "Reads the rows from the previous round of a recursive query."),
        ("Foreign Scan", "Reads a table on another server."),
        ("Key Lookup", "Goes back to the table for columns the index does not hold, once for each row. Adding those columns to the index with INCLUDE removes this step."),
        ("RID Lookup", "Goes back to the table for columns the index does not hold, once for each row."),
        ("Nested Loop", "For each row on the first branch, looks for matches on the second one. Good for few rows, slow for many."),
        ("Merge Join", "Walks through two sorted inputs side by side. Fast when both are already sorted."),
        ("Hash Match (Aggregate", "Groups rows by putting them in buckets in memory."),
        ("Hash Match", "Puts one input into buckets in memory, then looks up each row of the other. Good for large, unsorted inputs."),
        ("Hash Join", "Puts one input into buckets in memory, then looks up each row of the other. Good for large, unsorted inputs."),
        ("Adaptive Join", "Chooses between a hash join and nested loops while running, depending on how many rows arrive."),
        ("Incremental Sort", "Sorts rows that are already partly in order."),
        ("Top N Sort", "Sorts, but only keeps the first rows. Needed for TOP with ORDER BY."),
        ("Distinct Sort", "Sorts the rows and drops duplicates."),
        ("Sort", "Puts rows in order. It has to collect every row first, so it can be costly. An index in the same order avoids it."),
        ("Stream Aggregate", "Calculates totals while reading rows that are already in group order."),
        ("HashAggregate", "Groups rows by putting them in buckets in memory."),
        ("GroupAggregate", "Calculates totals while reading rows that are already in group order."),
        ("Window", "Calculates window functions (OVER) over each frame of rows."),
        ("Aggregate", "Calculates totals such as COUNT, SUM or AVG."),
        ("Segment", "Marks where each PARTITION BY group begins."),
        ("Sequence Project", "Numbers the rows for ROW_NUMBER, RANK and similar functions."),
        ("Compute Scalar", "Calculates a new value for each row, such as an expression or a type conversion."),
        ("Filter", "Drops rows that do not pass a test, often HAVING or a test on a window function."),
        ("Top", "Passes on only the first rows, then stops the steps that feed it."),
        ("Limit", "Passes on only the first rows, then stops the steps that feed it."),
        ("Table Spool", "Keeps a temporary copy of rows so they can be read again."),
        ("Index Spool", "Builds a temporary index for this query. A real index might be better."),
        ("Lazy Spool", "Keeps a temporary copy of rows so they can be read again."),
        ("Materialize", "Keeps rows in memory so they can be read again."),
        ("Memoize", "Remembers earlier lookups so the same one is not repeated."),
        ("Concatenation", "Puts the results of several inputs after each other, as in UNION ALL."),
        ("Append", "Puts the results of several inputs after each other, as in UNION ALL."),
        ("Recursive Union", "Repeats the second part of a recursive WITH query until it finds nothing new."),
        ("Parallelism", "Spreads the work over several processor cores or collects it again."),
        ("Gather", "Collects rows from several worker processes."),
        ("Hash", "Loads its input into buckets in memory for the hash join above it."),
        ("Unique", "Drops rows that repeat the one before."),
        ("Insert", "Writes new rows to the table and its indexes."),
        ("Update", "Changes rows in the table and its indexes."),
        ("Delete", "Removes rows from the table and its indexes."),
    ];
    let o = op.to_lowercase();
    TEXT.iter().find(|(k, _)| o.contains(&k.to_lowercase())).map_or("", |x| x.1)
}

/// `[Db].[Sales].[Orders].[Sales] as [o].[Sales]` becomes `o.Sales`.
fn plain(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    // Reads `[a].[b].[c]` and returns its parts.
    fn chain(mut s: &str) -> (Vec<&str>, &str) {
        let mut v = Vec::new();
        while let Some(r) = s.strip_prefix('[') {
            let Some(e) = r.find(']') else { break };
            v.push(&r[..e]);
            s = &r[e + 1..];
            match s.strip_prefix(".[") {
                Some(_) => s = &s[1..],
                None => break,
            }
        }
        (v, s)
    }
    while let Some(c) = rest.chars().next() {
        if c == '\'' {
            let e = rest[1..].find('\'').map_or(rest.len(), |k| k + 2);
            out += &rest[..e];
            rest = &rest[e..];
        } else if c == '[' {
            let (mut v, mut after) = chain(rest);
            if v.is_empty() {
                out.push('[');
                rest = &rest[1..];
                continue;
            }
            if let Some(a) = after.strip_prefix(" as ").filter(|a| a.starts_with('[')) {
                (v, after) = chain(a);
            }
            out += &v[v.len().saturating_sub(2)..].join(".");
            rest = after;
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// Fills in each step's share from the cost of its whole branch.
fn shares(steps: &mut [Step], total: &[f64]) {
    let own: Vec<f64> = steps.iter().enumerate().map(|(i, s)| if i == 0 { 0.0 } else { (total[i] - s.kids.iter().map(|k| total[*k]).sum::<f64>()).max(0.0) }).collect();
    let all: f64 = own.iter().sum();
    for (s, o) in steps.iter_mut().zip(own) {
        s.share = if all > 0.0 { o / all } else { 0.0 };
    }
}

fn check_estimates(steps: &mut [Step]) {
    for s in steps.iter_mut().skip(1) {
        if let Some(r) = s.rows {
            let (a, b) = (r.max(1.0), s.est_rows.max(1.0));
            if a.max(b) >= 100.0 && a.max(b) / a.min(b) >= 10.0 {
                s.warnings.push(format!("The server expected {} rows but got {}. Old statistics can cause this.", count(s.est_rows), count(r)));
            }
        }
    }
}

/// 1234567 as 1,234,567
pub fn count(n: f64) -> String {
    let t = format!("{:.0}", n.round().max(0.0));
    let mut out = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn result_step(name: &str) -> Step {
    Step { name: name.to_owned(), group: Group::Result, object: String::new(), share: 0.0, est_rows: 0.0, rows: None, ms: None, details: Vec::new(), warnings: Vec::new(), kids: Vec::new() }
}

/// The statement hands on what its first step produced.
fn finish(mut steps: Vec<Step>, total: &[f64], sql: &str, ms: Option<f64>, ideas: Vec<String>) -> Plan {
    if let Some(k) = steps[0].kids.first().copied() {
        (steps[0].est_rows, steps[0].rows) = (steps[k].est_rows, steps[k].rows);
    }
    shares(&mut steps, total);
    check_estimates(&mut steps);
    Plan { sql: sql.trim().to_owned(), steps, ms, ideas }
}

// ------------------------------------------------------------------ SQL Server

type Xml<'a> = roxmltree::Node<'a, 'a>;

fn num(n: Xml, a: &str) -> f64 {
    n.attribute(a).and_then(|v| v.parse().ok()).unwrap_or(0.0)
}

/// Elements inside a step, without entering the steps below it.
fn within<'a>(n: Xml<'a>, out: &mut Vec<Xml<'a>>) {
    for c in n.children().filter(|c| c.is_element()) {
        out.push(c);
        if c.tag_name().name() != "RelOp" {
            within(c, out);
        }
    }
}

fn column(n: Xml) -> String {
    let t = n.attribute("Alias").or(n.attribute("Table")).unwrap_or("").trim_matches(['[', ']']);
    let c = n.attribute("Column").unwrap_or("");
    if t.is_empty() { c.to_owned() } else { format!("{t}.{c}") }
}

fn rel_op(n: Xml, steps: &mut Vec<Step>, total: &mut Vec<f64>) -> usize {
    let mut inside = Vec::new();
    within(n, &mut inside);
    let named = |name: &str| inside.iter().filter(|c| c.tag_name().name() == name).copied().collect::<Vec<_>>();
    let list = |name: &str| {
        let mut v: Vec<String> = named(name).iter().flat_map(|l| l.descendants()).filter(|c| c.has_tag_name((l_ns(n), "ColumnReference"))).map(column).collect();
        v.dedup();
        v.join(", ")
    };
    let scalars = |name: &str| {
        let mut v: Vec<String> = Vec::new();
        for p in named(name) {
            if let Some(s) = p.descendants().find_map(|c| c.attribute("ScalarString")) {
                v.push(plain(s));
            }
        }
        v.join(" AND ")
    };
    let (physical, logical) = (n.attribute("PhysicalOp").unwrap_or("Step"), n.attribute("LogicalOp").unwrap_or(""));
    let lookup = named("IndexScan").iter().any(|i| matches!(i.attribute("Lookup"), Some("1" | "true")));
    let name = match (physical, logical) {
        ("Clustered Index Seek", _) if lookup => "Key Lookup".to_owned(),
        ("Sort", "TopN Sort") => "Top N Sort".into(),
        ("Sort", "Distinct Sort") => "Distinct Sort".into(),
        ("Hash Match" | "Nested Loops" | "Merge Join" | "Adaptive Join", l) if l != physical => format!("{physical} ({l})"),
        _ => physical.to_owned(),
    };
    let mut details: Vec<(String, String)> = Vec::new();
    let mut put = |k: &str, v: String| {
        if !v.is_empty() {
            details.push((k.to_owned(), v));
        }
    };
    // The object of a scan, seek or change; expressions name objects too, but deeper.
    let object = inside.iter().find(|c| c.tag_name().name() == "Object").map_or(String::new(), |o| {
        let part = |a: &str| o.attribute(a).unwrap_or("").trim_matches(['[', ']']);
        put("Index", part("Index").into());
        put("Alias", part("Alias").into());
        [part("Schema"), part("Table")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(".")
    });
    let mut seeks = Vec::new();
    for p in named("SeekPredicates").iter().flat_map(|s| s.descendants()).filter(|c| matches!(c.tag_name().name(), "Prefix" | "StartRange" | "EndRange")) {
        let cols: Vec<String> = p.descendants().filter(|c| c.tag_name().name() == "RangeColumns").flat_map(|c| c.children()).filter(|c| c.is_element()).map(column).collect();
        let vals: Vec<String> = p.descendants().filter(|c| c.tag_name().name() == "RangeExpressions").flat_map(|c| c.children()).filter_map(|c| c.attribute("ScalarString")).map(plain).collect();
        let op = match p.attribute("ScanType") {
            Some("GT") => ">",
            Some("GE") => ">=",
            Some("LT") => "<",
            Some("LE") => "<=",
            _ => "=",
        };
        seeks.push(format!("{} {op} {}", cols.join(", "), vals.join(", ")));
    }
    put("Looks for", seeks.join(" AND "));
    put("Test", scalars("Predicate"));
    put("Test on matches", scalars("ProbeResidual"));
    put("Matches on", [list("HashKeysBuild"), list("HashKeysProbe")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" = "));
    put("Merges on", [list("InnerSideJoinColumns"), list("OuterSideJoinColumns")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" = "));
    put("Passed to the second branch", list("OuterReferences"));
    let order: Vec<String> = named("OrderByColumn").iter().map(|c| c.children().find(|x| x.is_element()).map(column).unwrap_or_default() + if c.attribute("Ascending") == Some("0") || c.attribute("Ascending") == Some("false") { " DESC" } else { "" }).collect();
    put("Order", order.join(", "));
    put("Groups by", list("GroupBy"));
    let mut made = Vec::new();
    for d in named("DefinedValue") {
        let k: Vec<Xml> = d.children().filter(|c| c.is_element()).collect();
        if let [c, s, ..] = k[..]
            && let Some(e) = s.attribute("ScalarString")
        {
            made.push(format!("{} = {}", column(c), plain(e)));
        }
    }
    put("Calculates", made.join("\n"));
    let output = n.children().find(|c| c.tag_name().name() == "OutputList").map(|o| o.children().filter(|c| c.is_element()).map(column).collect::<Vec<_>>().join(", "));
    put("Passes on", output.unwrap_or_default());

    let (mut rows, mut ms) = (None, None);
    let threads = named("RunTimeCountersPerThread");
    if !threads.is_empty() {
        let sum = |a: &str| threads.iter().map(|t| num(*t, a)).sum::<f64>();
        rows = Some(sum("ActualRows"));
        ms = Some(threads.iter().map(|t| num(*t, "ActualElapsedms")).fold(0.0, f64::max));
        put("Times it ran", count(sum("ActualExecutions")));
        if threads.iter().any(|t| t.has_attribute("ActualRowsRead")) {
            put("Rows it had to read", count(sum("ActualRowsRead")));
        }
        if threads.iter().any(|t| t.has_attribute("ActualLogicalReads")) {
            put("Pages read (8 KB each)", count(sum("ActualLogicalReads")));
        }
    }
    let id = steps.len();
    let est_rows = num(n, "EstimateRows") * (1.0 + num(n, "EstimateRebinds") + num(n, "EstimateRewinds"));
    steps.push(Step { group: group(&format!("{name} {logical}")), name, object, share: 0.0, est_rows, rows, ms, details, warnings: warnings(&named("Warnings")), kids: Vec::new() });
    total.push(num(n, "EstimatedTotalSubtreeCost"));
    let kids: Vec<usize> = inside.iter().filter(|c| c.tag_name().name() == "RelOp").map(|c| rel_op(*c, steps, total)).collect();
    steps[id].kids = kids;
    id
}

fn l_ns<'a>(n: Xml<'a>) -> &'a str {
    n.tag_name().namespace().unwrap_or("")
}

fn warnings(list: &[Xml]) -> Vec<String> {
    let mut out = Vec::new();
    for w in list {
        if matches!(w.attribute("NoJoinPredicate"), Some("1" | "true")) {
            out.push("This join has no condition, so every row meets every other row.".to_owned());
        }
        for c in w.children().filter(|c| c.is_element()) {
            out.push(match c.tag_name().name() {
                "PlanAffectingConvert" => format!("A type conversion can stop an index from being used: {}", plain(c.attribute("Expression").unwrap_or(""))),
                "ColumnsWithNoStatistics" => "Some columns have no statistics, so the row estimates are guesses.".into(),
                "SpillToTempDb" | "SortSpillDetails" | "HashSpillDetails" | "ExchangeSpillDetails" => "It ran out of memory and wrote to disk (tempdb).".into(),
                "MemoryGrantWarning" => "It asked for much more or less memory than it used.".into(),
                other => format!("The server warns: {other}"),
            });
        }
    }
    out.dedup();
    out
}

pub fn from_xml(text: &str) -> Result<Vec<Plan>, String> {
    let text = text.trim_start_matches('\u{feff}');
    // An encoding="utf-16" header does not matter once the text is decoded.
    let doc = roxmltree::Document::parse(text).map_err(|e| format!("The plan could not be read: {e}"))?;
    let mut out = Vec::new();
    for q in doc.descendants().filter(|n| n.tag_name().name() == "QueryPlan") {
        let Some(top) = q.children().find(|c| c.tag_name().name() == "RelOp") else { continue };
        let stmt = q.ancestors().find(|a| a.has_attribute("StatementText"));
        let kind = stmt.and_then(|s| s.attribute("StatementType")).unwrap_or("Statement");
        let mut root = result_step(kind);
        root.warnings = warnings(&q.children().filter(|c| c.tag_name().name() == "Warnings").collect::<Vec<_>>());
        let (mut steps, mut total) = (vec![root], vec![0.0]);
        let k = rel_op(top, &mut steps, &mut total);
        steps[0].kids.push(k);
        let ideas = q
            .descendants()
            .filter(|n| n.tag_name().name() == "MissingIndex")
            .map(|m| {
                let cols = |u: &[&str]| -> String {
                    let g = m.children().filter(|g| g.attribute("Usage").is_some_and(|x| u.contains(&x)));
                    g.flat_map(|g| g.children()).filter_map(|c| c.attribute("Name")).collect::<Vec<_>>().join(", ")
                };
                let (keys, extra) = (cols(&["EQUALITY", "INEQUALITY"]), cols(&["INCLUDE"]));
                let table = m.attribute("Table").unwrap_or("");
                let impact = m.parent().map_or(0.0, |p| num(p, "Impact"));
                let sql = format!("CREATE INDEX [IX_{}] ON {}.{table} ({keys})", table.trim_matches(['[', ']']), m.attribute("Schema").unwrap_or(""));
                format!("The server thinks this index would make the query about {impact:.0}% cheaper:\n{sql}{}", if extra.is_empty() { String::new() } else { format!(" INCLUDE ({extra})") })
            })
            .collect();
        let ms = q.children().find(|c| c.tag_name().name() == "QueryTimeStats").map(|t| num(t, "ElapsedTime"));
        out.push(finish(steps, &total, stmt.and_then(|s| s.attribute("StatementText")).unwrap_or(""), ms, ideas));
    }
    Ok(out)
}

// ------------------------------------------------------------------ PostgreSQL

fn pg_step(v: &Value, steps: &mut Vec<Step>, total: &mut Vec<f64>) -> usize {
    let text = |k: &str| match &v[k] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let n = |k: &str| v[k].as_f64();
    let node = text("Node Type");
    let name = match (node.as_str(), text("Strategy").as_str()) {
        ("Aggregate", "Hashed" | "Mixed") => "HashAggregate".into(),
        ("Aggregate", "Sorted") => "GroupAggregate".into(),
        ("ModifyTable", _) => text("Operation"),
        ("Hash Join" | "Merge Join" | "Nested Loop", _) => format!("{node} ({})", text("Join Type")),
        _ => node.clone(),
    };
    let object = [text("Relation Name"), text("CTE Name"), text("Function Name"), text("Index Name")].into_iter().find(|s| !s.is_empty()).unwrap_or_default();
    let mut details: Vec<(String, String)> = Vec::new();
    for (k, label) in [
        ("Index Name", "Index"), ("Alias", "Alias"), ("Index Cond", "Looks for"), ("Recheck Cond", "Checks again"), ("Hash Cond", "Matches on"), ("Merge Cond", "Merges on"), ("Join Filter", "Test on matches"), ("Filter", "Test"),
        ("Sort Key", "Order"), ("Group Key", "Groups by"), ("Sort Method", "Sort method"), ("Subplan Name", "Part of the query"),
    ] {
        if !text(k).is_empty() {
            details.push((label.into(), text(k)));
        }
    }
    let loops = n("Actual Loops").unwrap_or(1.0);
    if n("Actual Loops").is_some() {
        details.push(("Times it ran".into(), count(loops)));
    }
    let removed = n("Rows Removed by Filter").unwrap_or(0.0) * loops;
    if removed > 0.0 {
        details.push(("Rows dropped by the test".into(), count(removed)));
    }
    let mut warnings = Vec::new();
    if text("Sort Space Type") == "Disk" || n("Hash Batches").is_some_and(|b| b > 1.0) {
        warnings.push("It ran out of memory and wrote to disk. A higher work_mem may help.".to_owned());
    }
    let id = steps.len();
    steps.push(Step {
        group: group(&name),
        name,
        object,
        share: 0.0,
        est_rows: n("Plan Rows").unwrap_or(0.0) * loops.max(1.0),
        rows: n("Actual Rows").map(|r| r * loops),
        ms: n("Actual Total Time").map(|t| t * loops),
        details,
        warnings,
        kids: Vec::new(),
    });
    total.push(n("Total Cost").unwrap_or(0.0));
    let kids = v["Plans"].as_array().map(|a| a.iter().map(|k| pg_step(k, steps, total)).collect()).unwrap_or_default();
    steps[id].kids = kids;
    id
}

pub fn from_json(text: &str, sql: &str) -> Result<Plan, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("The plan could not be read: {e}"))?;
    let v = &v[0];
    if v["Plan"].is_null() {
        return Err("The server sent no plan for this statement.".into());
    }
    let first = sql.split(|c: char| !c.is_alphabetic()).find(|w| !w.is_empty()).unwrap_or("Statement").to_uppercase();
    let (mut steps, mut total) = (vec![result_step(if first == "WITH" { "SELECT" } else { &first })], vec![0.0]);
    let k = pg_step(&v["Plan"], &mut steps, &mut total);
    steps[0].kids.push(k);
    Ok(finish(steps, &total, sql, v["Execution Time"].as_f64(), Vec::new()))
}

/// Statements PostgreSQL can explain.
pub fn can_explain(sql: &str) -> bool {
    let Ok(t) = crate::parse::tokens(sql, Dialect::Postgres) else { return false };
    t.iter().find(|t| t.up != "(").is_some_and(|t| matches!(t.up.as_str(), "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "VALUES"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_short() {
        assert_eq!(plain("[SalesDB].[Sales].[Orders].[Sales] as [o].[Sales]>(10) AND [Expr1002]='[x].[y]'"), "o.Sales>(10) AND Expr1002='[x].[y]'");
        assert_eq!(plain("[SalesDB].[Sales].[Orders].[Sales]"), "Orders.Sales");
        assert_eq!(count(1234567.4), "1,234,567");
        assert_eq!(count(12.0), "12");
    }

    #[test]
    fn reads_postgres_json() {
        let j = r#"[{"Plan":{"Node Type":"Limit","Total Cost":10.0,"Plan Rows":3,"Actual Rows":3.0,"Actual Loops":1,"Plans":[
            {"Node Type":"Nested Loop","Join Type":"Inner","Total Cost":12.0,"Plan Rows":2,"Actual Rows":500,"Actual Loops":1,"Plans":[
              {"Node Type":"Seq Scan","Relation Name":"t","Filter":"(a > 1)","Total Cost":3.0,"Plan Rows":5,"Actual Rows":5,"Actual Loops":1},
              {"Node Type":"Index Scan","Relation Name":"u","Index Name":"u_pk","Total Cost":3.0,"Plan Rows":1,"Actual Rows":1,"Actual Loops":5}]}]},"Execution Time":1.5}]"#;
        let p = from_json(j, "select 1").unwrap();
        assert_eq!(p.steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["SELECT", "Limit", "Nested Loop (Inner)", "Seq Scan", "Index Scan"]);
        assert!((p.steps.iter().map(|s| s.share).sum::<f64>() - 1.0).abs() < 1e-9, "shares add up");
        assert_eq!((p.steps[2].kids.clone(), p.steps[4].rows, p.ms), (vec![3, 4], Some(5.0), Some(1.5)));
        assert_eq!(p.steps[2].warnings.len(), 1, "a wrong estimate is pointed out");
        assert!(can_explain("-- c\n(SELECT 1)") && !can_explain("CREATE TABLE t (a int)") && !can_explain("EXPLAIN ANALYZE DELETE FROM t"));
    }

    #[test]
    fn known_steps_have_words_and_groups() {
        for (o, g) in [("Clustered Index Scan", Group::Read), ("Hash Match (Inner Join) Inner Join", Group::Join), ("Hash Match (Aggregate) Aggregate", Group::Summarise), ("Top N Sort", Group::Sort), ("Clustered Index Insert Insert", Group::Change), ("Compute Scalar", Group::Other)] {
            assert_eq!(group(o), g, "{o}");
            assert!(!explain(o).is_empty(), "{o}");
        }
        assert!(explain("Hash Match (Aggregate)").contains("Groups"));
        assert!(explain("Hash").contains("Loads"));
    }
}
