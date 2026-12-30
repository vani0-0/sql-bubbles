# SQL Bubbles

Build SQL by connecting keyword bubbles, like Scratch blocks, or type SQL and watch it turn into bubbles. Run it on a real server and see its execution plan. Written in Rust.

## Start

With [Rust](https://rustup.rs) installed, run `cargo run --release`. The finished app is `target/release/sql-bubbles.exe`.

Press **Connect to a server**. The form is already filled in for `.\SQLEXPRESS` with your Windows login.

## Build a query

| Do this | To |
| --- | --- |
| Click the round + on a bubble, or drag it to empty space | Add a branch. The list knows your tables and columns |
| Drag the round + onto another bubble | Connect the two |
| Drag a bubble onto another | Connect it there |
| Drag a bubble up or down | Change the order |
| Drag a bubble far away, or click the middle of a wire | Disconnect it |
| Double-click a value | Type in it |
| Click ▶ on a START bubble | Run only that statement |
| `F5` | Run everything |
| `Tab`, `Delete`, `Ctrl+D`, `Ctrl+Z`, `Ctrl+Y` | Add a branch, delete, duplicate, undo, redo |

Only bubbles connected to a START run. A red outline means something is missing; hover to see what.

**Safe mode** (on by default) runs everything in a transaction and then undoes it, so you can practise `INSERT`, `UPDATE` and `DELETE`. With it off, the app asks before running anything that changes data.

## Type SQL

Type or paste into **Your SQL**, or use **File, Open .sql…**. The bubbles follow as you type, and changing a bubble rewrites the text.

- While a quote or comment is still open, the bubbles wait and the app shows the line.
- SQL the app does not know becomes a plain text bubble, so nothing you typed is lost or changed.
- Comments stay in the box until you change a bubble or press **Format**. Undo brings them back.

## Execution plan

The plan shows how the server gets your result. Rows flow from the tables on the right to your result on the left.

| Button | What it does |
| --- | --- |
| **Show the plan** (`Ctrl+L`) | Asks for the server's estimate. Nothing runs |
| **Run and measure** | Runs the query and shows the rows each step really handled. Safe mode and the question before changes apply |

Thicker wires carry more rows, the bar under a bubble is its share of the work, and a red ring marks the most expensive step. Click a bubble for an explanation. Plans work with SQL Server and PostgreSQL.

## Keyword map

All the words, grouped and coloured. **Every dialect** shows SQL Server, PostgreSQL and SQL standard words together.

## Good to know

- Servers: SQL Server (needs Microsoft ODBC Driver 17 or 18), PostgreSQL, and any other database through an ODBC connection string.
- Results show the first 1,000 rows. Queries stop after 60 seconds.
- Your bubbles are saved automatically in `%APPDATA%\sql-bubbles`. Passwords are never saved.

## For developers

| File | What it does |
| --- | --- |
| `src/sql.rs` | Bubble graph and SQL generator |
| `src/parse.rs` | Reads SQL text into bubbles |
| `src/plan.rs`, `src/plan_view.rs` | Reads and draws execution plans |
| `src/db.rs` | Server connections |
| `src/canvas.rs`, `src/map.rs`, `src/app.rs` | Canvas, keyword map, window |
| `assets/catalogue.json` | The words, made by `tools/build-catalogue.mjs` |

`cargo test` runs the offline tests, including ones that drive the window with a simulated mouse. `cargo test -- --ignored` runs the server tests; see `src/db.rs` for what they need.

Word lists and SQL Server descriptions come from [Microsoft's Transact-SQL reference](https://github.com/MicrosoftDocs/sql-docs) (CC BY 4.0, shortened). PostgreSQL words and descriptions come from PostgreSQL 18, and SQL standard words from its [key word appendix](https://www.postgresql.org/docs/18/sql-keywords-appendix.html).
