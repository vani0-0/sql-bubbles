//! Talks to the real server on a background thread, so the window never freezes.
use std::{
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use odbc_api::{
    Connection, ConnectionOptions, Cursor, CursorImpl, ResultSetMetadata, environment, escape_attribute_value,
    handles::{Diagnostics, SqlResult, SqlText, Statement},
};
use serde::{Deserialize, Serialize};
use tokio_postgres::{SimpleQueryMessage, config::SslMode};

use crate::{
    catalogue::Dialect,
    parse,
    plan::{self, Plan},
};

pub const MAX_ROWS: usize = 1000;
const QUERY_SECONDS: usize = 60;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Kind {
    SqlServer,
    Postgres,
    Odbc,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub kind: Kind,
    pub server: String,
    pub database: String,
    pub windows_login: bool,
    pub user: String,
    pub trust_cert: bool,
    /// Lives in memory only. A connection string can hold a password, so it is not saved either.
    #[serde(skip)]
    pub password: String,
    #[serde(skip)]
    pub odbc: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            kind: Kind::SqlServer,
            server: r".\SQLEXPRESS".into(),
            database: String::new(),
            windows_login: true,
            user: String::new(),
            trust_cert: true,
            password: String::new(),
            odbc: String::new(),
        }
    }
}

impl Config {
    pub fn dialect(&self) -> Dialect {
        if self.kind == Kind::Postgres { Dialect::Postgres } else { Dialect::SqlServer }
    }
}

#[derive(Clone, Default, Debug)]
pub struct Table {
    pub schema: String,
    pub name: String,
    pub is_view: bool,
    /// name, type
    pub columns: Vec<(String, String)>,
}

#[derive(Clone, Default, Debug)]
pub struct Info {
    pub version: String,
    pub database: String,
    pub databases: Vec<String>,
    pub tables: Vec<Table>,
}

#[derive(Clone, Default, Debug)]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    /// More rows existed than are kept.
    pub more: bool,
}

#[derive(Clone, Default, Debug)]
pub struct Outcome {
    pub sets: Vec<ResultSet>,
    pub messages: Vec<String>,
    pub error: Option<String>,
    pub elapsed: Duration,
    /// Changes were undone because safe mode was on.
    pub undone: bool,
}

pub enum Request {
    Connect(Box<Config>),
    Run { batches: Vec<String>, safe: bool },
    /// Asks how the server would run (or, when `actual`, just ran) the batches.
    Plan { batches: Vec<String>, actual: bool, safe: bool },
    Refresh,
    Disconnect,
}

pub enum Event {
    Connected(Info),
    ConnectFailed(String),
    Ran(Outcome),
    /// The outcome is there only when the batches really ran.
    Planned(Result<Vec<Plan>, String>, Option<Outcome>),
    Refreshed(Info),
}

pub struct Db {
    pub tx: Sender<Request>,
    pub rx: Receiver<Event>,
}

impl Db {
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, requests) = channel::<Request>();
        let (events, rx) = channel();
        std::thread::spawn(move || {
            let mut session: Option<Session> = None;
            for r in requests {
                let event = match r {
                    Request::Connect(cfg) => {
                        session = None;
                        match Session::open(&cfg).and_then(|mut s| s.info().map(|i| (s, i))) {
                            Ok((s, info)) => {
                                session = Some(s);
                                Event::Connected(info)
                            }
                            Err(e) => Event::ConnectFailed(e),
                        }
                    }
                    Request::Run { batches, safe } => Event::Ran(match &mut session {
                        Some(s) => s.run(&batches, safe),
                        None => Outcome { error: Some("Not connected to a server.".into()), ..Default::default() },
                    }),
                    Request::Plan { batches, actual, safe } => match &mut session {
                        Some(s) if actual => {
                            let (plans, out) = s.actual_plan(&batches, safe);
                            Event::Planned(plans, Some(out))
                        }
                        Some(s) => Event::Planned(s.estimated_plan(&batches), None),
                        None => Event::Planned(Err("Not connected to a server.".into()), None),
                    },
                    Request::Refresh => match session.as_mut().map(|s| s.info()) {
                        Some(Ok(i)) => Event::Refreshed(i),
                        _ => continue,
                    },
                    Request::Disconnect => {
                        session = None;
                        continue;
                    }
                };
                if events.send(event).is_err() {
                    break;
                }
                wake();
            }
        });
        Self { tx, rx }
    }
}

pub enum Session {
    Odbc { conn: Connection<'static>, kind: Kind },
    Pg { rt: tokio::runtime::Runtime, client: tokio_postgres::Client },
}

fn is_local(server: &str) -> bool {
    let host = server.split(['\\', ',', ':']).next().unwrap_or("").trim().to_lowercase();
    matches!(host.as_str(), "" | "." | "(local)" | "localhost" | "127.0.0.1")
}

/// Splits `host:port`.
fn host_port(server: &str) -> Result<(String, u16), String> {
    match server.trim().rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Ok((h.into(), p.parse().map_err(|_| format!("\"{p}\" is not a port number."))?)),
        _ => Ok((server.trim().into(), 5432)),
    }
}

/// Drops the bracketed driver prefixes so the server's own words come first.
fn plain_odbc_error(text: &str) -> String {
    let mut t = text;
    while let Some(rest) = t.trim_start().strip_prefix('[') {
        t = rest.split_once(']').map_or("", |x| x.1);
    }
    t.trim().to_owned()
}

/// odbc-api wraps the driver's text in call names and state codes; keep only the text.
fn readable(e: &odbc_api::Error) -> String {
    let all = e.to_string();
    let v: Vec<String> = all.split("Message: ").skip(1).filter_map(|m| m.split("\nState:").next()).map(plain_odbc_error).collect();
    if v.is_empty() { all } else { v.join("\n") }
}

fn diagnostics(h: &impl Diagnostics) -> Vec<String> {
    let mut out = Vec::new();
    for i in 1..=50 {
        let mut buf = Vec::with_capacity(1024);
        if h.diagnostic_record_vec(i, &mut buf).is_none() {
            break;
        }
        let text = String::from_utf16_lossy(&buf);
        out.push(plain_odbc_error(text.trim_end_matches('\0')));
    }
    out
}

impl Session {
    pub fn open(cfg: &Config) -> Result<Self, String> {
        match cfg.kind {
            Kind::Postgres => Self::open_pg(cfg),
            kind => Self::open_odbc(cfg, kind),
        }
    }

    fn open_odbc(cfg: &Config, kind: Kind) -> Result<Self, String> {
        let options = ConnectionOptions { login_timeout_sec: Some(10), ..Default::default() };
        let env = environment().map_err(|e| e.to_string())?;
        let esc = |s: &str| escape_attribute_value(s.trim()).into_owned();
        let tries: Vec<String> = if kind == Kind::Odbc {
            vec![cfg.odbc.clone()]
        } else {
            let login = if cfg.windows_login {
                "Trusted_Connection=yes;".to_owned()
            } else {
                format!("UID={};PWD={};", esc(&cfg.user), escape_attribute_value(&cfg.password))
            };
            let db = if cfg.database.trim().is_empty() { String::new() } else { format!("Database={};", esc(&cfg.database)) };
            let trust = if cfg.trust_cert { "yes" } else { "no" };
            ["ODBC Driver 18 for SQL Server", "ODBC Driver 17 for SQL Server"]
                .iter()
                .map(|d| format!("Driver={{{d}}};Server={};{db}{login}Encrypt=yes;TrustServerCertificate={trust};APP=SQL Bubbles;", esc(&cfg.server)))
                .collect()
        };
        let mut last = String::new();
        for s in tries {
            match env.connect_with_connection_string(&s, options.clone()) {
                Ok(conn) => return Ok(Session::Odbc { conn, kind }),
                Err(e) => {
                    last = readable(&e);
                    // IM002: that driver is not installed, so try the next one.
                    if !e.to_string().contains("IM002") {
                        break;
                    }
                    if kind == Kind::SqlServer {
                        last = "Microsoft ODBC Driver 18 for SQL Server is not installed.".into();
                    }
                }
            }
        }
        Err(last)
    }

    fn open_pg(cfg: &Config) -> Result<Self, String> {
        let (host, port) = host_port(&cfg.server)?;
        let host = if matches!(host.as_str(), "" | "." | "localhost") { "127.0.0.1".into() } else { host };
        let mut c = tokio_postgres::Config::new();
        c.host(&host)
            .port(port)
            .user(if cfg.user.trim().is_empty() { "postgres" } else { cfg.user.trim() })
            .dbname(if cfg.database.trim().is_empty() { "postgres" } else { cfg.database.trim() })
            .application_name("SQL Bubbles")
            .connect_timeout(Duration::from_secs(10))
            // Off this computer, never fall back to an unencrypted connection silently.
            .ssl_mode(if is_local(&cfg.server) || cfg.trust_cert { SslMode::Prefer } else { SslMode::Require });
        if !cfg.password.is_empty() {
            c.password(&cfg.password);
        }
        let tls = native_tls::TlsConnector::builder().danger_accept_invalid_certs(cfg.trust_cert).build().map_err(|e| e.to_string())?;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let client = rt.block_on(async {
            let (client, conn) = c.connect(postgres_native_tls::MakeTlsConnector::new(tls)).await.map_err(|e| pg_error(&e))?;
            tokio::spawn(conn);
            client.batch_execute(&format!("SET statement_timeout = '{QUERY_SECONDS}s'")).await.map_err(|e| pg_error(&e))?;
            Ok::<_, String>(client)
        })?;
        Ok(Session::Pg { rt, client })
    }

    fn rows(&mut self, sql: &str) -> Result<Vec<Vec<String>>, String> {
        let mut out = Outcome::default();
        match self.batch(sql, &mut out, usize::MAX) {
            Ok(()) => Ok(out.sets.pop().unwrap_or_default().rows.into_iter().map(|r| r.into_iter().map(Option::unwrap_or_default).collect()).collect()),
            Err(e) => Err(e),
        }
    }

    pub fn info(&mut self) -> Result<Info, String> {
        let mut info = Info::default();
        let kind = match self {
            Session::Odbc { kind, .. } => *kind,
            Session::Pg { .. } => Kind::Postgres,
        };
        let (head, dbs, cols) = match kind {
            Kind::SqlServer => (
                "SELECT CONCAT('SQL Server ', CAST(SERVERPROPERTY('ProductVersion') AS varchar(40)), ' ', CAST(SERVERPROPERTY('Edition') AS varchar(80))), DB_NAME()",
                "SELECT name FROM sys.databases WHERE state = 0 AND HAS_DBACCESS(name) = 1 ORDER BY CASE WHEN database_id <= 4 THEN 1 ELSE 0 END, name",
                "SELECT s.name, o.name, CASE o.type WHEN 'V' THEN '1' ELSE '0' END, c.name, t.name FROM sys.objects o JOIN sys.schemas s ON s.schema_id = o.schema_id JOIN sys.columns c ON c.object_id = o.object_id JOIN sys.types t ON t.user_type_id = c.user_type_id WHERE o.type IN ('U','V') AND o.is_ms_shipped = 0 ORDER BY s.name, o.name, c.column_id",
            ),
            Kind::Postgres => (
                "SELECT 'PostgreSQL ' || split_part(current_setting('server_version'), ' ', 1), current_database()",
                "SELECT datname FROM pg_database WHERE NOT datistemplate AND has_database_privilege(datname, 'CONNECT') ORDER BY datname",
                "SELECT n.nspname, c.relname, CASE WHEN c.relkind IN ('v','m') THEN '1' ELSE '0' END, a.attname, format_type(a.atttypid, a.atttypmod) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped WHERE c.relkind IN ('r','v','m','p','f') AND n.nspname NOT IN ('pg_catalog','information_schema') AND n.nspname NOT LIKE 'pg_toast%' ORDER BY 1, 2, a.attnum",
            ),
            Kind::Odbc => (
                "",
                "",
                "SELECT c.TABLE_SCHEMA, c.TABLE_NAME, '0', c.COLUMN_NAME, c.DATA_TYPE FROM INFORMATION_SCHEMA.COLUMNS c ORDER BY c.TABLE_SCHEMA, c.TABLE_NAME, c.ORDINAL_POSITION",
            ),
        };
        if kind == Kind::Odbc {
            // Not every database behind ODBC has INFORMATION_SCHEMA; queries still work without it.
            info.version = "ODBC connection".into();
        } else {
            let mut h = self.rows(head)?.pop().unwrap_or_default().into_iter();
            info.version = h.next().unwrap_or_default();
            info.database = h.next().unwrap_or_default();
            info.databases = self.rows(dbs)?.into_iter().filter_map(|r| r.into_iter().next()).collect();
        }
        let rows = match self.rows(cols) {
            Ok(r) => r,
            Err(_) if kind == Kind::Odbc => Vec::new(),
            Err(e) => return Err(e),
        };
        for r in rows {
            let [schema, name, view, col, ty] = <[String; 5]>::try_from(r).unwrap_or_default();
            if info.tables.last().is_none_or(|t| t.schema != schema || t.name != name) {
                info.tables.push(Table { schema, name, is_view: view == "1", columns: Vec::new() });
            }
            info.tables.last_mut().unwrap().columns.push((col, ty));
        }
        Ok(info)
    }

    /// Runs each batch in order and stops at the first error. In safe mode everything happens
    /// inside one transaction that is always rolled back.
    pub fn run(&mut self, batches: &[String], safe: bool) -> Outcome {
        let t = Instant::now();
        let mut out = Outcome { undone: safe, ..Default::default() };
        let r = self.begin(safe).and_then(|()| batches.iter().try_for_each(|b| self.batch(b, &mut out, MAX_ROWS)));
        out.error = r.err();
        if safe {
            if let Err(e) = self.rollback() {
                out.undone = false;
                out.messages.push(format!("Could not confirm that the changes were undone: {e}"));
            }
        } else if let Session::Odbc { kind: Kind::SqlServer, .. } = self
            && self.rows("SELECT @@TRANCOUNT").is_ok_and(|r| r.first().is_some_and(|r| r[0] != "0"))
        {
            out.messages.push("A transaction is still open. Run COMMIT to keep the changes or ROLLBACK to undo them.".into());
        }
        out.elapsed = t.elapsed();
        out
    }

    fn kind(&self) -> Kind {
        match self {
            Session::Odbc { kind, .. } => *kind,
            Session::Pg { .. } => Kind::Postgres,
        }
    }

    /// PostgreSQL's plan for one statement. A prepared statement can hold only one command,
    /// so nothing else can slip in and run.
    fn pg_plan(&mut self, sql: &str, actual: bool) -> Result<Plan, String> {
        let Session::Pg { rt, client } = self else { return Err("This is not a PostgreSQL connection.".into()) };
        let q = format!("EXPLAIN ({}FORMAT JSON) {sql}", if actual { "ANALYZE, " } else { "" });
        let rows = rt.block_on(client.query(&q, &[])).map_err(|e| pg_error(&e))?;
        let text = rows.first().ok_or("The server sent no plan.")?.try_get::<_, JsonText>(0).map_err(|e| pg_error(&e))?;
        plan::from_json(&text.0, sql)
    }

    /// The plan without running anything.
    pub fn estimated_plan(&mut self, batches: &[String]) -> Result<Vec<Plan>, String> {
        match self.kind() {
            Kind::Postgres => {
                let mut out = Vec::new();
                for s in batches.iter().map(|b| parse::split(b, Dialect::Postgres)).collect::<Result<Vec<_>, _>>()?.concat() {
                    if plan::can_explain(&s) {
                        out.push(self.pg_plan(&s, false)?);
                    }
                }
                Ok(out)
            }
            Kind::SqlServer => {
                guard_plan_switches(batches)?;
                let mut out = Outcome::default();
                self.batch("SET SHOWPLAN_XML ON", &mut out, 1)?;
                let r = batches.iter().try_for_each(|b| self.batch(b, &mut out, usize::MAX));
                // While it is on the server runs nothing, so a failure here cannot do harm.
                self.batch("SET SHOWPLAN_XML OFF", &mut Outcome::default(), 1)?;
                r?;
                take_plans(&mut out)
            }
            Kind::Odbc => Err(NO_PLANS.into()),
        }
    }

    /// Runs the batches and reports what really happened in each step.
    pub fn actual_plan(&mut self, batches: &[String], safe: bool) -> (Result<Vec<Plan>, String>, Outcome) {
        let failed = |e: String| (Err(e.clone()), Outcome { error: Some(e), ..Default::default() });
        match self.kind() {
            Kind::Odbc => failed(NO_PLANS.into()),
            Kind::SqlServer => {
                if let Err(e) = guard_plan_switches(batches).and_then(|()| self.batch("SET STATISTICS XML ON", &mut Outcome::default(), 1)) {
                    return failed(e);
                }
                let mut out = self.run(batches, safe);
                let off = self.batch("SET STATISTICS XML OFF", &mut Outcome::default(), 1);
                let plans = take_plans(&mut out).and_then(|p| off.map(|()| p));
                (match &out.error { Some(e) => Err(e.clone()), None => plans }, out)
            }
            Kind::Postgres => {
                let t = Instant::now();
                let mut out = Outcome { undone: safe, ..Default::default() };
                let mut plans = Vec::new();
                let r = self.begin(safe).and_then(|()| {
                    for s in batches.iter().map(|b| parse::split(b, Dialect::Postgres)).collect::<Result<Vec<_>, _>>()?.concat() {
                        if plan::can_explain(&s) {
                            plans.push(self.pg_plan(&s, true)?);
                        } else {
                            self.batch(&s, &mut out, MAX_ROWS)?;
                        }
                    }
                    Ok(())
                });
                out.error = r.clone().err();
                if safe && let Err(e) = self.rollback() {
                    out.undone = false;
                    out.messages.push(format!("Could not confirm that the changes were undone: {e}"));
                }
                if r.is_ok() {
                    out.messages.push("PostgreSQL sends only the plan when it measures a query. Press Run to see the rows.".into());
                }
                out.elapsed = t.elapsed();
                (r.map(|()| plans), out)
            }
        }
    }

    fn begin(&mut self, safe: bool) -> Result<(), String> {
        match self {
            Session::Odbc { conn, .. } => conn.set_autocommit(!safe).map_err(|e| readable(&e)),
            Session::Pg { rt, client } if safe => rt.block_on(client.batch_execute("BEGIN")).map_err(|e| pg_error(&e)),
            Session::Pg { .. } => Ok(()),
        }
    }

    fn rollback(&mut self) -> Result<(), String> {
        match self {
            Session::Odbc { conn, .. } => conn.rollback().and_then(|()| conn.set_autocommit(true)).map_err(|e| readable(&e)),
            Session::Pg { rt, client } => rt.block_on(client.batch_execute("ROLLBACK")).map_err(|e| pg_error(&e)),
        }
    }

    fn batch(&mut self, sql: &str, out: &mut Outcome, cap: usize) -> Result<(), String> {
        match self {
            Session::Odbc { conn, .. } => {
                // GO separates batches for Microsoft's tools; the server itself does not know it.
                let mut batch = String::new();
                for line in sql.lines().chain(["GO"]) {
                    if line.trim().eq_ignore_ascii_case("GO") {
                        if !batch.trim().is_empty() {
                            odbc_batch(conn, &batch, out, cap)?;
                        }
                        batch.clear();
                    } else {
                        batch += line;
                        batch.push('\n');
                    }
                }
                Ok(())
            }
            Session::Pg { rt, client } => rt.block_on(async {
                let mut stream = std::pin::pin!(client.simple_query_raw(sql).await.map_err(|e| pg_error(&e))?);
                let mut set: Option<ResultSet> = None;
                while let Some(m) = stream.next().await {
                    match m.map_err(|e| pg_error(&e))? {
                        SimpleQueryMessage::RowDescription(cols) => {
                            set = Some(ResultSet { columns: cols.iter().map(|c| c.name().to_owned()).collect(), ..Default::default() });
                        }
                        SimpleQueryMessage::Row(row) => {
                            let s = set.get_or_insert_default();
                            if s.rows.len() < cap {
                                s.rows.push((0..row.len()).map(|i| row.get(i).map(str::to_owned)).collect());
                            } else {
                                s.more = true;
                            }
                        }
                        SimpleQueryMessage::CommandComplete(n) => match set.take() {
                            Some(s) => out.sets.push(s),
                            None => out.messages.push(rows_changed(n as usize)),
                        },
                        _ => {}
                    }
                }
                Ok(())
            }),
        }
    }
}

const NO_PLANS: &str = "Execution plans work with SQL Server and PostgreSQL connections.";

/// A script that switches plan mode itself could make the server run what was only to be explained.
fn guard_plan_switches(batches: &[String]) -> Result<(), String> {
    let up = batches.join("\n").to_uppercase();
    if up.contains("SHOWPLAN") || up.contains("STATISTICS XML") {
        return Err("Take SET SHOWPLAN and SET STATISTICS XML out of your SQL. The app switches them itself.".into());
    }
    Ok(())
}

/// Moves the plans out of the results.
fn take_plans(out: &mut Outcome) -> Result<Vec<Plan>, String> {
    let (plans, sets): (Vec<_>, Vec<_>) = std::mem::take(&mut out.sets).into_iter().partition(|s| s.columns.len() == 1 && s.columns[0].ends_with("XML Showplan"));
    out.sets = sets;
    let texts = plans.iter().flat_map(|s| &s.rows).filter_map(|r| r[0].as_deref());
    Ok(texts.map(plan::from_xml).collect::<Result<Vec<_>, _>>()?.concat())
}

/// JSON kept as text.
struct JsonText(String);
impl<'a> tokio_postgres::types::FromSql<'a> for JsonText {
    fn from_sql(_: &tokio_postgres::types::Type, raw: &'a [u8]) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        Ok(Self(std::str::from_utf8(raw)?.to_owned()))
    }
    fn accepts(ty: &tokio_postgres::types::Type) -> bool {
        *ty == tokio_postgres::types::Type::JSON
    }
}

fn rows_changed(n: usize) -> String {
    format!("{n} row{} affected.", if n == 1 { "" } else { "s" })
}

fn pg_error(e: &tokio_postgres::Error) -> String {
    match e.as_db_error() {
        Some(d) => [Some(d.message()), d.detail(), d.hint()].into_iter().flatten().collect::<Vec<_>>().join("\n"),
        None => {
            // The outer message is generic; the cause says what went wrong.
            let mut s = e.to_string();
            let mut cause = std::error::Error::source(e);
            while let Some(c) = cause {
                s = format!("{s}: {c}");
                cause = c.source();
            }
            s
        }
    }
}

fn odbc_batch(conn: &Connection<'_>, sql: &str, out: &mut Outcome, cap: usize) -> Result<(), String> {
    let mut stmt = conn.preallocate().map_err(|e| readable(&e))?.into_handle();
    let _ = stmt.set_query_timeout_sec(QUERY_SECONDS);
    // SAFETY: no parameters are bound to this statement.
    let mut state = unsafe { stmt.exec_direct(&SqlText::new(sql)) };
    // A batch can return several results, some of them only a row count.
    loop {
        match state {
            SqlResult::Success(()) => {}
            // PRINT and warnings arrive here.
            SqlResult::SuccessWithInfo(()) => out.messages.extend(diagnostics(&stmt)),
            // NoData: an UPDATE or DELETE that matched nothing, or the end of the results.
            SqlResult::NoData => {}
            _ => {
                let d = diagnostics(&stmt);
                return Err(if d.is_empty() { "The server reported an error without details.".into() } else { d.join("\n") });
            }
        }
        let cols = match stmt.num_result_cols() {
            SqlResult::Success(n) | SqlResult::SuccessWithInfo(n) => n,
            _ => 0,
        };
        if cols > 0 {
            // SAFETY: the statement has a result set, so it is in cursor state.
            let mut cursor = unsafe { CursorImpl::new(stmt.as_stmt_ref()) };
            let read = read_set(&mut cursor, cols as u16, cap);
            // Keep the cursor open: closing it would throw away the results that follow.
            let _ = cursor.into_stmt();
            out.sets.push(read.map_err(|e| readable(&e))?);
        } else if let SqlResult::Success(n) | SqlResult::SuccessWithInfo(n) = stmt.row_count()
            && n >= 0
        {
            out.messages.push(rows_changed(n as usize));
        }
        // SAFETY: no buffers are bound to this statement.
        state = unsafe { stmt.more_results() };
        if matches!(state, SqlResult::NoData) {
            return Ok(());
        }
    }
}

fn read_set<C: Cursor + ResultSetMetadata>(cursor: &mut C, cols: u16, cap: usize) -> Result<ResultSet, odbc_api::Error> {
    let mut set = ResultSet { columns: cursor.column_names()?.collect::<Result<_, _>>()?, ..Default::default() };
    while let Some(mut row) = cursor.next_row()? {
        if set.rows.len() == cap {
            set.more = true;
            break;
        }
        let mut cells = Vec::with_capacity(cols as usize);
        for c in 1..=cols {
            let mut buf: Vec<u16> = Vec::with_capacity(256);
            cells.push(row.get_wide_text(c, &mut buf)?.then(|| String::from_utf16_lossy(&buf)));
        }
        set.rows.push(cells);
    }
    Ok(set)
}

/// Run against real servers: `cargo test -- --ignored`.
/// SQL Server: .\SQLEXPRESS with Windows login; only tempdb is written to.
/// PostgreSQL: set BUBBLES_PG=host:port and BUBBLES_PG_USER (trust login) for a throwaway server.
#[cfg(test)]
mod live {
    use super::*;

    fn batches(b: &[&str]) -> Vec<String> {
        b.iter().map(|s| s.to_string()).collect()
    }
    fn mssql() -> Session {
        Session::open(&Config { database: "tempdb".into(), ..Default::default() }).expect("connects")
    }
    fn pg() -> Session {
        let var = |n| std::env::var(n).expect("BUBBLES_PG and BUBBLES_PG_USER are set");
        Session::open(&Config { kind: Kind::Postgres, server: var("BUBBLES_PG"), user: var("BUBBLES_PG_USER"), ..Default::default() }).expect("connects")
    }

    #[test]
    #[ignore]
    fn mssql_plans() {
        let mut s = mssql();
        let q = "SELECT TOP 3 o.type, COUNT(*) AS n FROM sys.objects o JOIN sys.columns c ON c.object_id = o.object_id WHERE o.object_id > 5 GROUP BY o.type ORDER BY n DESC";
        let p = s.estimated_plan(&batches(&[q])).unwrap();
        assert_eq!(p.len(), 1);
        assert!(p[0].steps.len() > 3 && p[0].steps.iter().all(|s| s.rows.is_none()));
        assert!((p[0].steps.iter().map(|s| s.share).sum::<f64>() - 1.0).abs() < 1e-6);
        // An estimate never runs the SQL, also not across GO.
        let make = "CREATE TABLE dbo.sql_bubbles_plantest (id int)\nGO\nSELECT 1 AS one";
        s.estimated_plan(&batches(&[make])).unwrap();
        assert!(s.estimated_plan(&batches(&["SET SHOWPLAN_XML OFF", make])).is_err());
        let there = "SELECT COUNT(*) FROM sys.tables WHERE name = 'sql_bubbles_plantest'";
        assert_eq!(s.rows(there).unwrap()[0][0], "0");
        assert!(s.estimated_plan(&batches(&["SELECT * FROM no_such_table"])).unwrap_err().contains("no_such_table"));
        // The session still runs queries afterwards.
        assert_eq!(s.run(&batches(&["SELECT 5 AS five"]), true).sets[0].rows[0][0].as_deref(), Some("5"));

        let (p, o) = s.actual_plan(&batches(&["SELECT TOP 1500 object_id FROM sys.all_columns", "SELECT 2 AS two", "SELECT * FROM sys.objects WHERE object_id = -1"]), true);
        assert_eq!((o.error.clone(), o.sets.len()), (None, 3), "{:?}", o.messages);
        let p = p.unwrap();
        assert_eq!(p[0].steps[0].rows, Some(1500.0), "counts every row, not only the ones shown");
        assert_eq!(p.last().unwrap().steps[0].rows, Some(0.0));
        // Changes made while measuring are undone in safe mode.
        let (p, o) = s.actual_plan(&batches(&["CREATE TABLE dbo.sql_bubbles_plantest (id int)", "INSERT INTO dbo.sql_bubbles_plantest VALUES (1), (2)"]), true);
        assert!(p.unwrap().iter().any(|p| p.steps[0].name == "INSERT") && o.undone);
        assert_eq!(s.rows(there).unwrap()[0][0], "0");
    }

    #[test]
    #[ignore]
    fn pg_plans() {
        let mut s = pg();
        let q = "SELECT relkind, count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace GROUP BY 1 ORDER BY 2 DESC LIMIT 3";
        let p = s.estimated_plan(&batches(&[q, "CREATE TABLE plan_t (a int)"])).unwrap();
        assert_eq!((p.len(), p[0].steps[1].name.as_str(), p[0].steps[1].rows), (1, "Limit", None));
        // Text after a semicolon is explained too, never run.
        s.estimated_plan(&batches(&["SELECT 1; CREATE TABLE plan_t (a int)"])).unwrap();
        assert!(s.estimated_plan(&batches(&["SELECT a FROM plan_t"])).unwrap_err().contains("plan_t"));
        let (p, o) = s.actual_plan(&batches(&["CREATE TABLE plan_t (a int)", "INSERT INTO plan_t SELECT generate_series(1, 5000)", "SELECT * FROM plan_t WHERE a > 10"]), true);
        assert_eq!(o.error, None);
        let p = p.unwrap();
        assert_eq!((p.len(), p[1].steps[0].rows), (2, Some(4990.0)));
        assert!(p[1].ms.is_some());
        assert!(s.estimated_plan(&batches(&["SELECT a FROM plan_t"])).is_err(), "safe mode undid the table");
    }

    #[test]
    #[ignore]
    fn mssql_info_types_and_messages() {
        let mut s = mssql();
        let i = s.info().unwrap();
        assert!(i.version.starts_with("SQL Server"), "{i:?}");
        assert_eq!(i.database, "tempdb");
        let o = s.run(&batches(&["SELECT 1 AS a, N'Zoë 日本' AS b, NULL AS c, CAST(1.50 AS decimal(5,2)) AS d; PRINT 'hello'; SELECT 2 AS z"]), true);
        assert_eq!(o.error, None);
        assert_eq!(o.sets.len(), 2, "{o:?}");
        assert_eq!(o.sets[0].columns, ["a", "b", "c", "d"]);
        assert_eq!(o.sets[0].rows[0], [Some("1".into()), Some("Zoë 日本".into()), None, Some("1.50".into())]);
        assert!(o.messages.iter().any(|m| m == "hello"), "{o:?}");
    }

    #[test]
    #[ignore]
    fn mssql_long_values_row_cap_and_go() {
        let mut s = mssql();
        let o = s.run(&batches(&["SELECT REPLICATE(CAST('x' AS varchar(max)), 20000) AS big\nGO\nSELECT TOP 1500 a.object_id FROM sys.all_columns a\nGO\nSELECT 7 AS after_cap"]), true);
        assert_eq!(o.error, None);
        assert_eq!(o.sets[0].rows[0][0].as_ref().unwrap().len(), 20000);
        assert_eq!((o.sets[1].rows.len(), o.sets[1].more), (MAX_ROWS, true));
        assert_eq!(o.sets[2].rows[0][0].as_deref(), Some("7"));
    }

    #[test]
    #[ignore]
    fn mssql_safe_mode_undoes_and_real_mode_keeps() {
        let mut s = mssql();
        let exists = "SELECT COUNT(*) FROM sys.tables WHERE name = 'sql_bubbles_selftest'";
        let make = ["CREATE TABLE dbo.sql_bubbles_selftest (id int)", "INSERT INTO dbo.sql_bubbles_selftest VALUES (1), (2)"];
        let o = s.run(&batches(&make), true);
        assert_eq!(o.error, None);
        assert!(o.undone && o.messages.contains(&"2 rows affected.".to_string()), "{o:?}");
        assert_eq!(s.rows(exists).unwrap()[0][0], "0");
        let o = s.run(&batches(&make), false);
        assert_eq!(o.error, None);
        let kept = s.rows(exists).unwrap()[0][0].clone();
        let o = s.run(&batches(&["DROP TABLE dbo.sql_bubbles_selftest"]), false);
        assert_eq!((o.error, kept.as_str()), (None, "1"));
    }

    #[test]
    #[ignore]
    fn mssql_errors_are_readable_and_session_survives() {
        let mut s = mssql();
        let o = s.run(&batches(&["SELECT * FROM no_such_table", "SELECT 1"]), true);
        assert_eq!(o.error.as_deref(), Some("Invalid object name 'no_such_table'."));
        assert!(o.sets.is_empty());
        assert_eq!(s.run(&batches(&["SELECT 1"]), true).error, None);
        let o = s.run(&batches(&["BEGIN TRANSACTION"]), false);
        assert!(o.messages.iter().any(|m| m.contains("still open")), "{o:?}");
        assert_eq!(s.run(&batches(&["ROLLBACK"]), false).error, None);
    }

    #[test]
    #[ignore]
    fn pg_types_safe_mode_and_errors() {
        let mut s = pg();
        assert!(s.info().unwrap().version.starts_with("PostgreSQL"));
        let o = s.run(&batches(&["SELECT 1 AS a, 'Zoë' AS b, NULL AS c; SELECT generate_series(1, 1500) AS n"]), true);
        assert_eq!(o.error, None);
        assert_eq!(o.sets[0].rows[0], [Some("1".into()), Some("Zoë".into()), None]);
        assert_eq!((o.sets[1].rows.len(), o.sets[1].more), (MAX_ROWS, true));
        let make = ["CREATE TABLE sql_bubbles_selftest (id int)", "INSERT INTO sql_bubbles_selftest VALUES (1), (2)"];
        let o = s.run(&batches(&make), true);
        assert_eq!(o.error, None);
        assert!(o.messages.contains(&"2 rows affected.".to_string()), "{o:?}");
        assert!(s.info().unwrap().tables.iter().all(|t| t.name != "sql_bubbles_selftest"));
        assert_eq!(s.run(&batches(&make), false).error, None);
        let t = s.info().unwrap().tables.into_iter().find(|t| t.name == "sql_bubbles_selftest");
        assert_eq!(s.run(&batches(&["DROP TABLE sql_bubbles_selftest"]), false).error, None);
        assert_eq!(t.unwrap().columns, [("id".to_string(), "integer".to_string())]);
        let o = s.run(&batches(&["SELECT * FROM nope"]), true);
        assert!(o.error.unwrap().contains("\"nope\" does not exist"));
        assert_eq!(s.run(&batches(&["SELECT 1"]), true).error, None);
    }
}
