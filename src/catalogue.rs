//! Every keyword the app knows, embedded at build time from assets/catalogue.json.
use std::{
    collections::{HashMap, HashSet}, 
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};

pub const MSSQL: u8 = 1;
pub const PG: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Dialect {
    SqlServer,
    Postgres,
}

impl Dialect {
    pub fn bit(self) -> u8 {
        match self {
            Dialect::SqlServer => MSSQL,
            Dialect::Postgres => PG,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Dialect::SqlServer => "SQL Server",
            Dialect::Postgres => "PostgreSQL",
        }
    }
}

/// How a bubble joins its branches into SQL text.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// `WORD a b`
    Space,
    /// `WORD a, b`
    List,
    /// `WORD a AND b`
    And,
    /// `WORD a` with no comma after it (DISTINCT, TOP)
    Lead,
    /// `WORD(a, b)`
    Func,
    /// `WORD(a AS b)`
    FuncAs,
    /// `WORD(a FROM b)`
    FuncFrom,
    /// `a WORD b`
    Infix,
    /// `a WORD`
    Postfix,
    /// `a WORD b AND c`
    Between,
    /// `a WORD (b, c)`
    InList,
    /// `WORD (a b)`
    Paren,
    /// `WORD (a, b)`
    Tuple,
    /// `VALUES (a, b)` or `VALUES (…), (…)`
    Values,
    /// `WORD … END`
    Wrap,
    /// `WHEN a THEN b`
    Then,
    /// `WORD` or `WORD(a, b)`
    Type,
    /// `x.word(a)`
    Method,
    /// A value, column, table or free text; branches follow it
    Text,
    /// The hat bubble: one statement
    Start,
    /// A nested query
    Query,
    /// `name AS (query)`
    Named,
}

impl Style {
    pub const PICKABLE: [(Style, &'static str); 12] = [
        (Style::Space, "WORD a b"),
        (Style::List, "WORD a, b"),
        (Style::And, "WORD a AND b"),
        (Style::Func, "WORD(a, b)"),
        (Style::FuncAs, "WORD(a AS b)"),
        (Style::Infix, "a WORD b"),
        (Style::Postfix, "a WORD"),
        (Style::Between, "a WORD b AND c"),
        (Style::InList, "a WORD (b, c)"),
        (Style::Paren, "WORD (a b)"),
        (Style::Tuple, "WORD (a, b)"),
        (Style::Wrap, "WORD … END"),
    ];
}

/// name, dialects, category, group, style, description, syntax, is-everyday-word
#[derive(Deserialize)]
struct Row(String, u8, String, String, Style, String, String, u8);

pub struct Item {
    pub name: String,
    pub dialects: u8,
    pub cat: usize,
    pub group: String,
    pub style: Style,
    pub desc: String,
    pub syntax: String,
    pub everyday: bool,
}

pub struct Category {
    pub name: &'static str,
    pub rgb: (u8, u8, u8),
}

/// Colours follow the Scratch block palette, extended for the extra categories.
pub const CATEGORIES: [Category; 18] = [
    Category { name: "Query", rgb: (0x4C, 0x97, 0xFF) },
    Category { name: "Joins and sets", rgb: (0x99, 0x66, 0xFF) },
    Category { name: "Conditions", rgb: (0x59, 0xC0, 0x59) },
    Category { name: "Aggregate functions", rgb: (0xFF, 0xAB, 0x19) },
    Category { name: "Window functions", rgb: (0xFF, 0x8C, 0x1A) },
    Category { name: "Text functions", rgb: (0xCF, 0x63, 0xCF) },
    Category { name: "Number functions", rgb: (0x0F, 0xBD, 0x8C) },
    Category { name: "Date and time", rgb: (0x5C, 0xB1, 0xD6) },
    Category { name: "Convert and NULL", rgb: (0xE0, 0x6C, 0x9F) },
    Category { name: "JSON, XML and AI", rgb: (0x7E, 0x8C, 0xE0) },
    Category { name: "Data types", rgb: (0xB5, 0xA6, 0x42) },
    Category { name: "Change data", rgb: (0xFF, 0x66, 0x80) },
    Category { name: "Build objects", rgb: (0xD9, 0x7B, 0x4F) },
    Category { name: "Programming", rgb: (0x3F, 0xA7, 0x96) },
    Category { name: "Security and admin", rgb: (0x8A, 0x7F, 0xA8) },
    Category { name: "System functions", rgb: (0x7C, 0x96, 0xA8) },
    Category { name: "Every other word", rgb: (0x9A, 0xA0, 0xA6) },
    Category { name: "Your data", rgb: (0xF2, 0xC9, 0x4C) },
];
pub const YOUR_DATA: usize = 17;

pub fn items() -> &'static [Item] {
    static ITEMS: OnceLock<Vec<Item>> = OnceLock::new();
    ITEMS.get_or_init(|| {
        let rows: Vec<Row> = serde_json::from_str(include_str!("../assets/catalogue.json"))
            .expect("assets/catalogue.json is valid");
        rows.into_iter()
            .map(|r| Item {
                cat: CATEGORIES.iter().position(|c| c.name == r.2).expect("known category"),
                name: r.0,
                dialects: r.1,
                group: r.3,
                style: r.4,
                desc: r.5,
                syntax: r.6,
                everyday: r.7 == 1,
            })
            .collect()
    })
}

/// Finds a keyword by name. Everyday words win when a name is used twice.
pub fn find(name: &str) -> Option<usize> {
    static INDEX: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let mut m = HashMap::new();
            for (i, it) in items().iter().enumerate() {
                let slot = m.entry(it.name.as_str()).or_insert(i);
                if it.everyday && !items()[*slot].everyday {
                    *slot = i;
                }
            }
            m
        })
        .get(name)
        .copied()
}

/// Every entry with this name; a few names exist twice.
pub fn find_all(name: &str) -> &'static [usize] {
    static ALL: OnceLock<HashMap<&'static str, Vec<usize>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut m: HashMap<&'static str, Vec<usize>> = HashMap::new();
        for (i, it) in items().iter().enumerate() {
            m.entry(it.name.as_str()).or_default().push(i);
        }
        m
    })
    .get(name)
    .map_or(&[], Vec::as_slice)
}

/// Words that cannot be used as a plain table or column name.
pub fn is_reserved(word: &str, d: Dialect) -> bool {
    static SETS: OnceLock<[HashSet<&'static str>; 2]> = OnceLock::new();
    let sets = SETS.get_or_init(|| [8, 16].map(|bit| items().iter().filter(|i| i.dialects & bit != 0).map(|i| i.name.as_str()).collect()));
    sets[d as usize].contains(word.to_uppercase().as_str())
}
