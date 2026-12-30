// Rebuilds assets/catalogue.json. Only needed to refresh the keyword list; the app embeds the result.
//   node tools/build-catalogue.mjs <sql-docs>/docs/t-sql <dir with kw,fn,ty,op .tsv from PostgreSQL> <sql-keywords-appendix.html>
import fs from 'node:fs';
import path from 'node:path';
const [tsqlDir, pgDir, isoFile] = process.argv.slice(2);
const MS = 1, PG = 2, ISO = 4, MS_RESERVED = 8, PG_RESERVED = 16; // reserved = must be quoted as a name
const items = new Map();

// style = how a bubble joins its branches (see src/sql.rs)
function add(name, d, cat, group, style, desc = '', syntax = '') {
  const old = items.get(name);
  if (old) {
    old.d |= d;
    if (!old.desc && desc) old.desc = desc;
    if (!old.syntax && syntax) old.syntax = syntax;
    return old;
  }
  const it = { name, d, cat, group, style, desc, syntax };
  items.set(name, it);
  return it;
}

// ---------- 1. curated grammar: dialects | category | group | style | words
const curated = `
3|Query|Main clauses|list|SELECT;GROUP BY;ORDER BY;PARTITION BY
3|Query|Main clauses|space|FROM
3|Query|Main clauses|and|WHERE;HAVING
3|Query|Limit and shape rows|lead|DISTINCT;ALL
1|Query|Limit and shape rows|lead|TOP
2|Query|Limit and shape rows|lead|DISTINCT ON
2|Query|Limit and shape rows|space|LIMIT
3|Query|Limit and shape rows|space|OFFSET;FETCH NEXT;ROWS ONLY;WITH TIES
1|Query|Limit and shape rows|space|PERCENT;OPTION;FOR JSON PATH;FOR JSON AUTO;FOR XML PATH;FOR XML AUTO
3|Query|Limit and shape rows|space|INTO
3|Query|Names and order|space|AS;ASC;DESC;COLLATE
2|Query|Names and order|space|NULLS FIRST;NULLS LAST
3|Query|Grouping extras|func|GROUPING SETS;ROLLUP;CUBE
3|Query|Temporary results|list|WITH
2|Query|Temporary results|list|WITH RECURSIVE
3|Joins and sets|Joins|space|JOIN;INNER JOIN;LEFT JOIN;RIGHT JOIN;FULL JOIN;LEFT OUTER JOIN;RIGHT OUTER JOIN;FULL OUTER JOIN;CROSS JOIN
2|Joins and sets|Joins|space|NATURAL JOIN;LATERAL
1|Joins and sets|Joins|space|CROSS APPLY;OUTER APPLY
3|Joins and sets|Joins|and|ON
2|Joins and sets|Joins|tuple|USING
3|Joins and sets|Set operators|space|UNION;UNION ALL;EXCEPT;INTERSECT
2|Joins and sets|Set operators|space|EXCEPT ALL;INTERSECT ALL
1|Joins and sets|Pivot|paren|PIVOT;UNPIVOT
3|Conditions|Combine|infix|AND;OR
3|Conditions|Combine|space|NOT
3|Conditions|Compare|infix|=;<>;!=;>;<;>=;<=;IS DISTINCT FROM;IS NOT DISTINCT FROM
3|Conditions|Match|infix|LIKE;NOT LIKE
2|Conditions|Match|infix|ILIKE;NOT ILIKE;SIMILAR TO;~;~*;!~;!~*
3|Conditions|Match|between|BETWEEN;NOT BETWEEN
3|Conditions|Match|inlist|IN;NOT IN
3|Conditions|Match|paren|EXISTS;NOT EXISTS;ANY;SOME
3|Conditions|Empty values|postfix|IS NULL;IS NOT NULL
2|Conditions|Empty values|postfix|IS TRUE;IS FALSE;IS NOT TRUE;IS NOT FALSE
3|Conditions|If this then that|wrap|CASE
3|Conditions|If this then that|then|WHEN
3|Conditions|If this then that|space|ELSE;THEN
3|Conditions|Arithmetic|infix|+;-;*;/;%
2|Conditions|Arithmetic|infix|^
2|Conditions|Text and JSON operators|infix|->;->>;#>;#>>;@>;<@;@@
3|Conditions|Text and JSON operators|infix|||
3|Conditions|Bit operators|infix|&;|
1|Conditions|Bit operators|infix|^
1|Programming|Compound assignment|infix|+=;-=;*=;/=;%=;&=;^=;|=;||=
3|Conditions|Constants|space|NULL;DEFAULT
2|Conditions|Constants|space|TRUE;FALSE
3|Conditions|Constants|space|CURRENT_TIMESTAMP;CURRENT_USER;SESSION_USER
3|Aggregate functions|Aggregate|func|COUNT;SUM;AVG;MAX;MIN
1|Aggregate functions|Aggregate|func|COUNT_BIG;CHECKSUM_AGG;APPROX_COUNT_DISTINCT;PRODUCT;ANY_VALUE
3|Aggregate functions|Statistics|func|STDEV;STDEVP;VAR;VARP
3|Aggregate functions|Collect into one value|func|STRING_AGG
3|Aggregate functions|Collect into one value|func|JSON_ARRAYAGG;JSON_OBJECTAGG
2|Aggregate functions|Aggregate modifiers|paren|FILTER
3|Aggregate functions|Aggregate modifiers|paren|WITHIN GROUP
3|Aggregate functions|Grouping info|func|GROUPING
1|Aggregate functions|Grouping info|func|GROUPING_ID
3|Window functions|Rank|func|ROW_NUMBER;RANK;DENSE_RANK;CUME_DIST;PERCENT_RANK;NTILE
3|Window functions|Value (analytics)|func|LEAD;LAG;FIRST_VALUE;LAST_VALUE
2|Window functions|Value (analytics)|func|NTH_VALUE
3|Window functions|Value (analytics)|func|PERCENTILE_CONT;PERCENTILE_DISC
3|Window functions|Window setup|paren|OVER
3|Window functions|Window setup|space|WINDOW
3|Window functions|Frame|space|ROWS;RANGE
3|Window functions|Frame|between|ROWS BETWEEN;RANGE BETWEEN
2|Window functions|Frame|between|GROUPS BETWEEN
3|Window functions|Frame|space|UNBOUNDED PRECEDING;UNBOUNDED FOLLOWING;CURRENT ROW;PRECEDING;FOLLOWING
1|Window functions|Frame|space|IGNORE NULLS;RESPECT NULLS
3|Convert and NULL|Convert|funcas|CAST
1|Convert and NULL|Convert|funcas|TRY_CAST;PARSE;TRY_PARSE
1|Convert and NULL|Convert|func|CONVERT;TRY_CONVERT
2|Convert and NULL|Convert|infix|::
3|Convert and NULL|NULL functions|func|COALESCE;NULLIF
1|Convert and NULL|NULL functions|func|ISNULL
1|Convert and NULL|Logical functions|func|IIF;CHOOSE
3|Convert and NULL|Logical functions|func|GREATEST;LEAST
3|Date and time|Time zones|space|AT TIME ZONE
2|Date and time|Interval|space|INTERVAL
2|Date and time|Parts and maths|funcfrom|EXTRACT
2|Text functions|Text|funcfrom|OVERLAY
3|Change data|Add rows|space|INSERT INTO;DEFAULT VALUES
3|Change data|Add rows|values|VALUES
3|Change data|Change rows|space|UPDATE
3|Change data|Change rows|list|SET
3|Change data|Remove rows|space|DELETE FROM;TRUNCATE TABLE
3|Change data|Merge|space|MERGE INTO
1|Change data|Merge|space|USING
3|Change data|Merge|space|WHEN MATCHED THEN;WHEN NOT MATCHED THEN
1|Change data|Merge|space|WHEN NOT MATCHED BY SOURCE THEN
1|Change data|See what changed|list|OUTPUT
2|Change data|See what changed|list|RETURNING
2|Change data|Merge|space|ON CONFLICT;DO NOTHING;DO UPDATE
3|Build objects|Tables|space|CREATE TABLE;ALTER TABLE;DROP TABLE;ADD;ALTER COLUMN;DROP COLUMN
2|Build objects|Tables|space|CREATE TEMP TABLE;RENAME TO;RENAME COLUMN
3|Build objects|Views|space|CREATE VIEW;DROP VIEW
1|Build objects|Views|space|CREATE OR ALTER VIEW;ALTER VIEW
2|Build objects|Views|space|CREATE OR REPLACE VIEW;CREATE MATERIALIZED VIEW;REFRESH MATERIALIZED VIEW
3|Build objects|Indexes|space|CREATE INDEX;CREATE UNIQUE INDEX;DROP INDEX
1|Build objects|Indexes|space|CREATE CLUSTERED INDEX;CREATE NONCLUSTERED INDEX;CREATE COLUMNSTORE INDEX
1|Build objects|Indexes|tuple|INCLUDE
3|Build objects|Rules on columns|space|NOT NULL;PRIMARY KEY;FOREIGN KEY;REFERENCES;UNIQUE;CONSTRAINT;ON DELETE CASCADE;ON UPDATE CASCADE
3|Build objects|Rules on columns|paren|CHECK
1|Build objects|Rules on columns|func|IDENTITY
3|Build objects|Databases and schemas|space|CREATE SCHEMA;DROP SCHEMA;CREATE DATABASE;DROP DATABASE;IF EXISTS;IF NOT EXISTS
3|Build objects|Procedures and triggers|space|CREATE PROCEDURE;DROP PROCEDURE;CREATE TRIGGER;CREATE FUNCTION
1|Build objects|Procedures and triggers|space|CREATE OR ALTER PROCEDURE
2|Build objects|Procedures and triggers|space|CREATE OR REPLACE FUNCTION
3|Programming|Transactions|space|COMMIT;ROLLBACK
1|Programming|Transactions|space|BEGIN TRANSACTION;SAVE TRANSACTION
3|Programming|Blocks|wrap|BEGIN
1|Programming|Blocks|wrap|BEGIN TRY;BEGIN CATCH
1|Programming|Flow|space|IF;WHILE;BREAK;CONTINUE;RETURN;GOTO;WAITFOR DELAY;PRINT;THROW;GO
1|Programming|Variables|list|DECLARE
1|Programming|Run a procedure|space|EXEC;EXECUTE
2|Programming|Run a procedure|space|CALL
2|Programming|Look inside|space|EXPLAIN;EXPLAIN ANALYZE
`;
for (const line of curated.trim().split('\n')) {
  const [d, cat, group, style] = line.split('|', 4);
  const words = line.slice([d, cat, group, style].join('|').length + 1);
  for (const w of words.split(';')) if (w) add(w, +d, cat, group, style).curated = true;
}
add('( , )', 7, 'Your data', 'Brackets', 'tuple', 'A bracketed, comma-separated list. Use it for column lists and for one row of VALUES.');
add('( )', 7, 'Your data', 'Brackets', 'paren', 'Brackets around whatever you connect.');
items.get('( , )').curated = items.get('( )').curated = true;

// ---------- 2. T-SQL reference pages
const clean = s => s.replace(/\[!INCLUDE\s*\[([^\]]*)\]\([^)]*\)\]/gi, (_, n) => ({ tsql: 'Transact-SQL', ssnoversion: 'SQL Server', 'ssnoversion-md': 'SQL Server', msconame: 'Microsoft' }[n.toLowerCase()] ?? ''))
  .replace(/!\[[^\]]*\]\([^)]*\)/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1').replace(/<[^>]+>/g, '').replace(/[*`]/g, '').replace(/\\([_*<>])/g, '$1').replace(/\s+/g, ' ').trim();
function page(file) {
  const raw = fs.readFileSync(file, 'utf8').replace(/\r/g, '').replace(/^\uFEFF/, '');
  const front = /^---\n([\s\S]*?)\n---/.exec(raw)?.[1] ?? '';
  const body = raw.slice(front.length);
  const title = clean(/^# (.+)$/m.exec(body)?.[1] ?? '').replace(/\s*\((Transact|Azure|Database|T-SQL|Parallel|Microsoft|DBCC|xml|SQL|geography|geometry|preview)[^)]*\)/gi, '').trim();
  const after = body.slice(body.search(/^# /m)).split('\n').slice(1).join('\n');
  let desc = '';
  for (const p of after.split(/\n\s*\n/)) {
    const line = p.trim();
    if (/^#/.test(line) && desc === '') { if (/syntax/i.test(line)) break; continue; }
    if (/^(:::|>|\[!INCLUDE|```|\||!\[|- |---|\d\.)/.test(line) || !line) continue;
    const c = clean(line);
    if (c.length > 25 && !/^(Applies to|Transact-SQL syntax conv)/i.test(c)) { desc = c; break; }
  }
  if (desc.length > 260) desc = (desc.slice(0, 260).match(/^[\s\S]*[.!?](?=\s)/)?.[0] ?? desc.slice(0, 250).replace(/\s\S*$/, '') + ' …');
  const blocks = [...body.matchAll(/```syntaxsql\n([\s\S]*?)```/g)].map(m => m[1]);
  const syntax = (blocks[0] ?? '').split('\n').map(l => l.trimEnd()).filter(l => l && !/^\s*--/.test(l)).slice(0, 14).join('\n');
  const range = /monikerRange:\s*"?([^"\n]*)/.exec(front)?.[1] ?? '';
  return { title, desc, syntax, blocks, cloud: range !== '' && !/sql-server/.test(range) };
}
const fnCat = n =>
  /^AI_/.test(n) ? ['JSON, XML and AI', 'AI and vectors'] :
  /^(SUM|AVG|MEDIAN|APPROX_|PRODUCT|STDEV|VAR)/.test(n) ? ['Aggregate functions', 'Aggregate'] :
  /DATE|TIME|^(DAY|MONTH|YEAR|EOMONTH)$|TIMEZONE/.test(n) && !/STATS|UPDATE|TIMESTAMP_|TIMETICKS/.test(n) ? ['Date and time', 'Date and time'] :
  /^(ASCII|CHAR|CHARINDEX|CONCAT|CONCAT_WS|DIFFERENCE|FORMAT|LEFT|LEN|LOWER|LTRIM|NCHAR|PATINDEX|QUOTENAME|REPLACE|REPLICATE|REVERSE|RIGHT|RTRIM|SOUNDEX|SPACE|STR|STRING_ESCAPE|STRING_SPLIT|STUFF|SUBSTRING|TRANSLATE|TRIM|UNICODE|UNISTR|UPPER|DATALENGTH)$/.test(n) ? ['Text functions', 'Text'] :
  /^REGEXP|^EDIT_DIST|^JARO/.test(n) ? ['Text functions', 'Pattern and fuzzy match'] :
  /^(ABS|ACOS|ASIN|ATAN|ATN2|CEILING|COS|COT|DEGREES|EXP|FLOOR|LOG|LOG10|PI|POWER|RADIANS|RAND|ROUND|SIGN|SIN|SQRT|SQUARE|TAN)$/.test(n) ? ['Number functions', 'Maths'] :
  /BIT|SHIFT/.test(n) ? ['Number functions', 'Bits'] :
  /JSON/.test(n) ? ['JSON, XML and AI', 'JSON'] : /^AI_|VECTOR/.test(n) ? ['JSON, XML and AI', 'AI and vectors'] : /XML/.test(n) ? ['JSON, XML and AI', 'XML'] :
  /CRYPT|CERT|KEY_|ASYMKEY|SYMKEY|SIGN|HASHBYTES|PWD/.test(n) ? ['Security and admin', 'Encryption functions'] :
  /USER|LOGIN|PERMI|MEMBER|PRINCIPAL|HAS_/.test(n) ? ['Security and admin', 'Who am I functions'] :
  /^@@/.test(n) ? ['System functions', 'Server variables'] : /^ERROR_|XACT_|CURSOR/.test(n) ? ['Programming', 'Error and state functions'] :
  /_ID|_NAME|PROPERTY|^OBJECT|^COL_|^TYPE_/.test(n) ? ['System functions', 'Object info'] : ['System functions', 'Other system functions'];
const stmtCat = n =>
  /^DBCC/.test(n) ? ['Security and admin', 'DBCC checks'] :
  /^(GRANT|DENY|REVOKE)|LOGIN|USER|ROLE|CREDENTIAL|CERTIFICATE|KEY|AUDIT|SIGNATURE|AUTHORIZATION|PERMISSION|CLASSIFICATION|SECURITY|EXECUTE AS|REVERT/.test(n) ? ['Security and admin', 'Permissions and keys'] :
  /^(BACKUP|RESTORE)/.test(n) ? ['Security and admin', 'Backup and restore'] :
  /^SET /.test(n) ? ['Security and admin', 'Session settings (SET)'] :
  /SERVER|ENDPOINT|AVAILABILITY|RESOURCE|WORKLOAD|EVENT|KILL|SHUTDOWN|CHECKPOINT|RECONFIGURE/.test(n) ? ['Security and admin', 'Server'] :
  /^(INSERT|UPDATE|DELETE|MERGE|TRUNCATE|BULK|COPY)/.test(n) ? ['Change data', 'Other statements'] :
  /SERVICE|QUEUE|CONVERSATION|MESSAGE TYPE|CONTRACT|ROUTE|BROKER|DIALOG|^SEND|^RECEIVE/.test(n) ? ['Build objects', 'Service Broker'] :
  /^CREATE/.test(n) ? ['Build objects', 'CREATE …'] : /^ALTER/.test(n) ? ['Build objects', 'ALTER …'] : /^DROP/.test(n) ? ['Build objects', 'DROP …'] :
  ['Programming', 'Other statements'];
const tokens = new Map(); // every upper-case word seen in official syntax diagrams
const dirs = ['functions', 'statements', 'language-elements', 'queries', 'data-types', 'database-console-commands', 'spatial-geography', 'spatial-geometry', 'xml'];
for (const dir of dirs) for (const f of fs.readdirSync(path.join(tsqlDir, dir)).filter(f => f.endsWith('.md'))) {
  const p = page(path.join(tsqlDir, dir, f));
  if (/visual studio|deprecated/i.test(p.title)) continue;
  for (const b of p.blocks) {
    const txt = b.replace(/--.*$/gm, '').replace(/\/\*[\s\S]*?\*\//g, '').replace(/'[^'\n]*'/g, '').replace(/<[^>\n]*>/g, '');
    for (const m of txt.matchAll(/(?<![\w@#$.])(?:@@)?[A-Z][A-Z0-9_]*[A-Z0-9](?![\w])/g)) if (!tokens.has(m[0])) tokens.set(m[0], p.title);
  }
  const suffix = p.cloud ? ' (Azure and Fabric only)' : '';
  if (/^spatial|^xml$/.test(dir)) {
    const m = /^\.?([A-Za-z]+)(\s*\(.*)?$/.exec(p.title.replace(/ \(.*/, ''));
    if (m && !/\s/.test(p.title.replace(/ \(.*/, '')) ) add('.' + m[1], MS, 'Data types', dir === 'xml' ? 'XML methods' : 'Map (spatial) methods', 'method', p.desc, p.syntax);
    continue;
  }
  if (dir === 'functions') {
    for (let n of p.title.replace(/&#x40;/g, '@').split(/\s+(?:and|or)\s+|,\s*/)) {
      n = n.trim().replace(/\(\)$/, '').replace(/\\/g, '');
      if (!/^(@@|\$)?[A-Z][A-Z0-9_]+$/.test(n)) continue;
      const [c, g] = fnCat(n);
      add(n, MS, c, g + suffix, n.startsWith('@@') ? 'space' : 'func', p.desc, p.syntax);
    }
    continue;
  }
  if (dir === 'data-types') continue;
  const t = p.title.replace(/\s*\.\.\.\s*/g, '...').trim();
  const mm = /^[A-Z][A-Z0-9_]+(?:[ .]{1,3}[A-Z0-9_]+)*(?= |$|\()/.exec(t)?.[0];
  if (mm && mm.length > 2 && !/^(SQL|T-SQL|TSQL|NULL and)/.test(t) && mm.split(' ').length < 8 && !/[a-z]{3}/.test(t.slice(mm.length))) {
    const [c, g] = stmtCat(mm);
    add(mm, MS, c, g + suffix, 'space', p.desc, p.syntax);
  }
}
// Pages whose title is a phrase rather than the keyword itself.
const from = (w, f) => { const p = page(path.join(tsqlDir, f)); const i = items.get(w); if (i) { i.desc ||= p.desc; i.syntax ||= p.syntax; } };
from('GROUP BY', 'queries/select-group-by-transact-sql.md'); from('ORDER BY', 'queries/select-order-by-clause-transact-sql.md'); from('OVER', 'queries/select-over-clause-transact-sql.md');
from('CAST', 'functions/cast-and-convert-transact-sql.md'); from('CONVERT', 'functions/cast-and-convert-transact-sql.md');

// ---------- 3. T-SQL data types
for (const [g, ws] of Object.entries({
  'Numbers': 'BIT TINYINT SMALLINT INT BIGINT DECIMAL NUMERIC MONEY SMALLMONEY FLOAT REAL', 'Text': 'CHAR VARCHAR TEXT NCHAR NVARCHAR NTEXT SYSNAME',
  'Date and time': 'DATE TIME DATETIME DATETIME2 SMALLDATETIME DATETIMEOFFSET', 'Binary': 'BINARY VARBINARY IMAGE',
  'Special': 'UNIQUEIDENTIFIER SQL_VARIANT XML CURSOR TABLE ROWVERSION HIERARCHYID GEOGRAPHY GEOMETRY JSON VECTOR' }))
  for (const w of ws.split(' ')) add(items.has(w) ? w + ' type' : w, MS, 'Data types', g, 'type');

// ---------- 4. T-SQL reserved words (three official lists) + clause words from the syntax diagrams
const res = fs.readFileSync(path.join(tsqlDir, 'language-elements/reserved-keywords-transact-sql.md'), 'utf8');
const lists = res.split(/^## /m);
const reserved = [...res.matchAll(/^\s{4,}([A-Z][A-Z_ -]*[A-Z])\s*$/gm)].map(m => m[1].trim());
const covered = w => items.has(w);
let nRes = 0;
lists.forEach((sec, i) => {
  for (const m of sec.matchAll(/^\s{4,}([A-Z][A-Z_ -]*[A-Z])\s*$/gm)) { nRes++; if (!covered(m[1])) add(m[1], MS, 'Every other word', i === 0 ? 'SQL Server reserved words' : i === 1 ? 'ODBC reserved words' : 'Reserved for the future', 'space', 'Reserved word in SQL Server.'); else items.get(m[1]).d |= MS; if (i === 0) items.get(m[1]).d |= MS_RESERVED; }
});
const letter = w => { const c = w.replace(/^@@/, '')[0]; return c < 'E' ? 'A–D' : c < 'J' ? 'E–I' : c < 'P' ? 'J–O' : c < 'S' ? 'P–R' : 'S–Z'; };
for (const [w, src] of tokens) if (!covered(w)) add(w, MS, 'Every other word', `SQL Server options ${letter(w)}`, 'space', `Option or clause word, used in ${src}.`);
  else items.get(w).d |= MS;

// ---------- 5. PostgreSQL, exported from a live server
const tsv = f => fs.readFileSync(path.join(pgDir, f + '.tsv'), 'utf8').split('\n').map(l => l.replace(/\r$/, '')).filter(Boolean).map(l => l.split('\t'));
const pgFns = tsv('fn');
const pgFnCat = (n, kind, ret) => {
  const u = n.toUpperCase();
  if (/(transfn|finalfn|combine|serialize|_accum|_inv)$/.test(n)) return ['System functions', `PostgreSQL internals ${letter(u)}`];
  if (kind === 'a') return ['Aggregate functions', /reg|stddev|var|corr|covar/.test(n) ? 'Statistics' : /agg/.test(n) ? 'Collect into one value' : 'Aggregate'];
  if (kind === 'w') return ['Window functions', 'Value (analytics)'];
  if (/^(json|jsonb|to_json|row_to_json|array_to_json)/.test(n) && !/(in|out|recv|send|eq|ne|lt|le|gt|ge|cmp|hash.*|transfn.*|finalfn.*)$/.test(n)) return ['JSON, XML and AI', 'JSON'];
  if (/^xml|xpath|_to_xml/.test(n)) return ['JSON, XML and AI', 'XML'];
  if (/^(date_|age$|now$|to_date|to_timestamp|make_(date|time|interval)|clock_timestamp|statement_timestamp|transaction_timestamp|timeofday|justify_|isfinite|timezone)/.test(n)) return ['Date and time', 'Date and time'];
  if (/^(ascii|btrim|chr|concat|concat_ws|format|initcap|left|length|lower|lpad|ltrim|md5|normalize|position|repeat|replace|reverse|right|rpad|rtrim|split_part|starts_with|strpos|substr|substring|to_char|to_hex|translate|upper|quote_|char_length|character_length|octet_length|bit_length|unistr|casefold|string_to_|overlay)/.test(n)) return ['Text functions', 'Text'];
  if (/^regexp_/.test(n)) return ['Text functions', 'Pattern and fuzzy match'];
  if (/^(abs|a?cosd?h?|a?sind?h?|a?tan2?d?h?|cotd?|cbrt|ceil|ceiling|degrees|div|erfc?|exp|factorial|floor|gamma|lgamma|gcd|lcm|ln|log|log10|mod|pi|pow|power|radians|random|random_normal|round|scale|min_scale|trim_scale|sign|sqrt|trunc|width_bucket|setseed|to_number)$/.test(n)) return ['Number functions', 'Maths'];
  if (/^(array_|unnest|cardinality|string_to_array|trim_array|generate_s)/.test(n)) return ['JSON, XML and AI', 'Arrays and series'];
  if (/^(ts_|to_ts|plainto|phraseto|websearch|setweight|strip$|numnode|querytree)/.test(n)) return ['Text functions', 'Full text search'];
  if (/^(nextval|currval|lastval|setval|gen_random_uuid|uuidv)/.test(n)) return ['System functions', 'Sequences and ids'];
  if (/^(has_|pg_has_role|sha\d|encrypt|current_user|session_user|row_security)/.test(n)) return ['Security and admin', 'Who am I functions'];
  if (/^pg_/.test(n)) return ['System functions', `PostgreSQL pg_… ${letter(n.slice(3).toUpperCase() || 'A')}`];
  return ['System functions', `PostgreSQL internals ${letter(u)}`];
};
const pgFnNames = new Set(pgFns.map(f => f[0].toUpperCase()));
for (const [n, kind, desc] of pgFns) {
  const [c, g] = pgFnCat(n, kind);
  const u = n.toUpperCase();
  if (items.has(u) && items.get(u).style !== 'func' && !items.get(u).curated) { items.get(u).d |= PG; continue; }
  add(u, PG, c, g, 'func', desc || (kind === 'a' ? 'PostgreSQL aggregate function.' : 'PostgreSQL function.'));
}
for (const [n, desc] of tsv('ty')) {
  if (/^"|handler$|^pg_|^any|cstring|internal|unknown|void|gtsvector/.test(n)) continue;
  const u = n.toUpperCase();
  const it = items.get(u);
  if (it && it.style === 'type') { it.d |= PG; continue; }
  add(it ? u + ' type' : u, PG, 'Data types', /INT|NUM|REAL|DOUBLE|MONEY/.test(u) && !/RANGE|INTERVAL|POINT/.test(u) ? 'Numbers' : /CHAR|TEXT/.test(u) ? 'Text' : /DATE|TIME|INTERVAL/.test(u) && !/RANGE/.test(u) ? 'Date and time' : 'Special', 'type', desc);
}
for (const w of ['SERIAL', 'BIGSERIAL', 'VARCHAR', 'TIMESTAMP', 'TIMESTAMPTZ', 'INT']) { const it = items.get(w); if (it) it.d |= PG; else add(w, PG, 'Data types', /SERIAL/.test(w) ? 'Numbers' : 'Date and time', 'type'); }
for (const [n, desc] of tsv('op')) { const it = items.get(n); if (it) { it.d |= PG; it.desc ||= desc ?? ''; } else add(n, PG, 'Conditions', 'More PostgreSQL operators', 'infix', desc ?? ''); }
let nPg = 0;
for (const [w, code, d] of tsv('kw')) { nPg++; if (covered(w)) items.get(w).d |= PG; else add(w, PG, 'Every other word', `PostgreSQL words ${letter(w)}`, 'space', `PostgreSQL keyword (${d}).`); if (code === 'R' || code === 'T') items.get(w).d |= PG_RESERVED; }

// ---------- 6. SQL standard words
const html = fs.readFileSync(isoFile, 'utf8');
let nIso = 0;
for (const m of html.matchAll(/<code class="token">([^<]+)<\/code><\/td>\s*<td>([\s\S]*?)<\/td>\s*<td>([\s\S]*?)<\/td>/g)) {
  if (!/reserved/.test(m[3])) continue;
  nIso++;
  const w = m[1].replace(/\u200b/g, '');
  const it = items.get(w); if (it) it.d |= ISO; else add(w, ISO, 'Every other word', `SQL standard only ${letter(w)}`, 'space', 'Word from the SQL:2023 standard. Neither SQL Server nor PostgreSQL uses it as a keyword.');
}

// ---------- hand-written descriptions for the words people meet first
const D = {
  'SELECT': 'Choose which columns to show.', 'FROM': 'Choose the table the rows come from.', 'WHERE': 'Keep only the rows that pass a test. Several branches are joined with AND.',
  'GROUP BY': 'Combine rows that share a value into one row.', 'HAVING': 'Filter groups, after GROUP BY.', 'ORDER BY': 'Sort the result.', 'DISTINCT': 'Remove duplicate rows.', 'TOP': 'Keep only the first N rows.', 'LIMIT': 'Keep only the first N rows.',
  'PARTITION BY': 'Restart a window calculation for each group, without merging rows.', 'OVER': 'Turn a function into a window function: it calculates across rows but keeps every row.', 'AS': 'Give a column or table a new name.',
  'ASC': 'Sort smallest first.', 'DESC': 'Sort largest first.', 'ON': 'The matching rule for a join.', 'INNER JOIN': 'Keep only rows that match on both sides.', 'JOIN': 'Same as INNER JOIN.',
  'LEFT JOIN': 'Keep every row on the left, plus matches from the right.', 'RIGHT JOIN': 'Keep every row on the right, plus matches from the left.', 'FULL JOIN': 'Keep every row from both sides.', 'CROSS JOIN': 'Pair every row with every row. No ON needed.',
  'UNION': 'Stack two results and remove duplicates.', 'UNION ALL': 'Stack two results and keep duplicates.', 'EXCEPT': 'Rows in the first result that are not in the second.', 'INTERSECT': 'Rows that appear in both results.',
  'AND': 'True when every branch is true.', 'OR': 'True when at least one branch is true.', 'NOT': 'Flip true and false.', 'LIKE': 'Match a text pattern. % means anything, _ means one character.', 'BETWEEN': 'Inside a range, both ends included. Connect value, low, high.',
  'IN': 'Equal to any value in a list. Connect the column first, then the values.', 'IS NULL': 'True when the value is missing.', 'IS NOT NULL': 'True when there is a value.', 'EXISTS': 'True when a subquery returns any row.',
  'CASE': 'If this, then that. Connect WHEN bubbles and an ELSE; END is added for you.', 'WHEN': 'Connect the test first, then the result.', 'ELSE': 'The result when no WHEN matched.', 'WITH': 'Name a temporary result (CTE) and use it below. Connect Name bubbles.',
  'INSERT INTO': 'Add rows to a table.', 'VALUES': 'The values to add. For several rows, connect one ( , ) bubble per row.', 'UPDATE': 'Change existing rows. Add a WHERE, or every row changes.', 'SET': 'The new values for UPDATE.', 'DELETE FROM': 'Remove rows. Add a WHERE, or every row goes.',
  'CAST': 'Change the data type. Connect the value first, then the type.', 'COUNT': 'Count rows.', 'SUM': 'Add the values up.', 'AVG': 'The average value.', 'MAX': 'The largest value.', 'MIN': 'The smallest value.',
  'ROW_NUMBER': 'Number the rows 1, 2, 3 with no ties.', 'RANK': 'Rank rows. Ties share a rank and leave a gap.', 'DENSE_RANK': 'Rank rows. Ties share a rank with no gap.', 'NTILE': 'Split rows into N roughly equal buckets.', 'CUME_DIST': 'Share of rows at or below this one.', 'PERCENT_RANK': 'Relative rank from 0 to 1.',
  'LEAD': 'Look at a later row. Branches: value, offset, default.', 'LAG': 'Look at an earlier row. Branches: value, offset, default.', 'FIRST_VALUE': 'The first value in the window.', 'LAST_VALUE': 'The last value in the window. Usually needs a ROWS BETWEEN frame.',
};
for (const [k, v] of Object.entries(D)) if (items.has(k)) items.get(k).desc = v; else console.warn('no item', k);
items.get('LIMIT').d = PG; items.get('TOP').d = MS; items.get('ILIKE').d = PG;

const catOrder = ['Query', 'Joins and sets', 'Conditions', 'Aggregate functions', 'Window functions', 'Text functions', 'Number functions', 'Date and time', 'Convert and NULL', 'JSON, XML and AI', 'Data types', 'Change data', 'Build objects', 'Programming', 'Security and admin', 'System functions', 'Every other word', 'Your data'];
const out = [...items.values()];
for (const i of out) if (!catOrder.includes(i.cat)) throw new Error('category ' + i.cat);
const first = new Map(); out.forEach(i => { const k = i.cat + '|' + i.group; if (!first.has(k)) first.set(k, first.size); });
out.sort((a, b) => catOrder.indexOf(a.cat) - catOrder.indexOf(b.cat) || first.get(a.cat + '|' + a.group) - first.get(b.cat + '|' + b.group) || (b.curated ? 1 : 0) - (a.curated ? 1 : 0) || (a.curated ? 0 : a.name < b.name ? -1 : 1));
fs.writeFileSync('assets/catalogue.json', '[\n' + out.map(i => JSON.stringify([i.name.replace(/ type$/, ''), i.d, i.cat, i.group, i.style, i.desc, i.syntax, i.curated ? 1 : 0])).join(',\n') + '\n]\n');

// ---------- coverage check: nothing from the official lists may be missing
const names = new Set(out.map(i => i.name));
const miss = (l) => l.filter(w => !names.has(w));
console.log({ total: out.length, tsqlReservedRows: nRes, tsqlSyntaxWords: tokens.size, pgKeywords: nPg, pgFunctions: pgFnNames.size, isoWords: nIso,
  missing: { reserved: miss(reserved), syntax: miss([...tokens.keys()]), pg: miss(tsv('kw').map(k => k[0])), pgfn: miss([...pgFnNames]) } });
console.table(catOrder.map(c => ({ c, ms: out.filter(i => i.cat === c && i.d & 1).length, pg: out.filter(i => i.cat === c && i.d & 2).length, groups: new Set(out.filter(i => i.cat === c).map(i => i.group)).size })));
