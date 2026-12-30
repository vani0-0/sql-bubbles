# SQL Bubbles

**See your SQL as connected bubbles.** Snap keywords together like Scratch blocks, or type SQL and watch it turn into bubbles. Then run it on your own SQL Server or PostgreSQL and see how the server did it.

A Windows desktop app written in Rust, made for people who are learning SQL.

![A JOIN query built from bubbles, with its SQL and its results below](docs/build.png)

## What it does

- **Build queries with the mouse.** Every keyword, table, column and value is a bubble. Connect them and the SQL writes itself.
- **Type SQL, get bubbles.** Both sides stay in step while you type.
- **Run it for real.** Connect to your server and see the results under your query.
- **Practise without fear.** Safe mode is on by default: your changes run and are then undone.
- **See the execution plan.** Every step is explained in plain words, and the most expensive one is marked.
- **Explore every keyword.** More than 5,000 words from SQL Server, PostgreSQL and the SQL standard, on one map.

## Get started

You need Windows and [Rust](https://rustup.rs) 1.96 or newer.

```
git clone https://github.com/vani0-0/sql-bubbles
cd sql-bubbles
cargo run --release
```

The first build takes a few minutes. After that you can start `target\release\sql-bubbles.exe` directly.

You can build queries without a server. To run them, press **Connect to a server**:

| Server | What you need |
| --- | --- |
| SQL Server | [Microsoft ODBC Driver](https://learn.microsoft.com/sql/connect/odbc/download-odbc-driver-for-sql-server) 17 or 18 |
| PostgreSQL | Nothing extra |
| Other databases | An ODBC driver and a connection string (experimental, no execution plans) |

The queries in the **Examples** menu use the SalesDB database from the free [SQL Ultimate Course](https://github.com/DataWithBaraa/sql-ultimate-course) by Data with Baraa.

## Build a query

Click the round **+** on a bubble and pick what comes next. Once you are connected, the list knows your tables and columns.

![Choosing a column for SELECT from a list of real columns](docs/add-branch.png)

| Do this | To |
| --- | --- |
| Click the round + on a bubble, or drag it to empty space | Add a branch |
| Drag the round + onto another bubble | Connect the two |
| Drag a bubble onto another | Connect it there |
| Drag a bubble up or down | Change the order |
| Drag a bubble far away, or click the middle of a wire | Disconnect it |
| Double-click a value | Type in it |
| Click ▶ on a START bubble | Run only that statement |
| `F5` | Run everything |
| `Tab`, `Delete`, `Ctrl+D`, `Ctrl+Z`, `Ctrl+Y` | Add a branch, delete, duplicate, undo, redo |

Only bubbles connected to a START run. A red outline means something is missing; hover to see what.

## Type SQL

Type or paste into **Your SQL**, or use **File → Open .sql…**. Changing a bubble rewrites the text.

![Typed SQL shown as bubbles](docs/type-sql.png)

- While a quote or comment is still open, the bubbles wait and the app shows the line.
- SQL the app does not know becomes a plain text bubble, so your query keeps its meaning.
- Comments stay until you change the query through a bubble or press **Format**. Undo brings them back.

## See the execution plan

Read it from right to left: tables are on the right, your result is on the left. Thicker wires carry more rows, the bar under a bubble is its share of the work, and a red ring marks the most expensive step. Click a bubble to learn what it does.

![An execution plan drawn as connected bubbles](docs/plan.png)

| Button | What it does |
| --- | --- |
| **Show the plan** (`Ctrl+L`) | Asks the server for its estimate. Nothing runs |
| **Run and measure** | Runs the query and shows the rows each step really handled |

## Explore the keywords

Open **Keyword map** to browse or search all the words. Click one to see what it does, and double-click to use it.

![The keyword map with window functions opened](docs/keyword-map.png)

## Good to know

- **Safe mode** runs everything in a transaction and rolls it back. Some commands, such as `EXEC` or `BACKUP`, cannot always be undone, so the app asks first. With safe mode off, it asks before anything that changes data.
- Results show the first 1,000 rows. Queries stop after 60 seconds.
- Your work is saved automatically in `%APPDATA%\sql-bubbles`. Passwords are never saved.
- Only tested on Windows 11.

Found a bug, or SQL that draws strangely? [Open an issue](https://github.com/vani0-0/sql-bubbles/issues) and include the query.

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

## Credits

SQL Server words and descriptions come from [Microsoft's Transact-SQL reference](https://github.com/MicrosoftDocs/sql-docs) (CC BY 4.0, shortened). PostgreSQL words and descriptions come from PostgreSQL 18, and SQL standard words from its [key word appendix](https://www.postgresql.org/docs/18/sql-keywords-appendix.html). The blocks idea comes from [Scratch](https://scratch.mit.edu).
