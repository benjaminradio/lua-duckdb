# luaduckdb

A native Lua module (Rust, [mlua](https://github.com/mlua-rs/mlua)) that binds the
[DuckDB](https://duckdb.org) C API. It does **not** compile DuckDB: it loads the official prebuilt
`libduckdb` at run time, so the module is under 1 MB, builds in seconds, and you can drop in
any compatible `libduckdb.so` / `duckdb.dll`. It is an ordinary Lua C module, so it works with
stock Lua 5.1–5.5 and Lus.

The API follows DuckDB and lua-sqlite3 (`open`, `exec`, `query`, `prepare`, `appender`, row
iterators) and adds one helper for the ecosystem it belongs to
([lua-xlsx](https://github.com/benjaminradio/lua-xlsx),
[lua-parquet](https://github.com/benjaminradio/lua-parquet)): query results can be turned into a
shared **data object**, and data objects can be loaded straight back into tables. Do the SQL parts
in SQL and the rest in Lua.

The package and the loadable module are both `luaduckdb` (`require("luaduckdb")`; Lua's `require`
cannot take a hyphen); the repository is `lua-duckdb`. The module name also differs from DuckDB's own
`duckdb.dll`, so a dropped-in engine never collides with it.

```lua
local duckdb = require("luaduckdb")
local db = duckdb.open("sales.duckdb")                       -- or duckdb.open() for in memory

db:exec("create table if not exists sales(region varchar, amount double, day date)")
db:insert("sales", { { region = "N", amount = 10.5, day = "2024-01-31" }, { region = "S", amount = 7 } })

for row in db:rows("select region, sum(amount) as total from sales group by 1 order by 1") do
  print(row.region, row.total)
end

local data = db:data("select * from sales where amount > ?", { 8 })  -- a data object
print(data.nrows, data[1].region, data[1][2], data[1].day)           -- 1  N  10.5  2024-01-31
```

## Install / build

### 1. libduckdb

The module needs the DuckDB C library at run time. Release archives bundle the one it was tested
with (MIT licensed, see `LICENSE-duckdb`) next to the module. To use your own, download
`libduckdb-<os>-<arch>.zip` from [DuckDB's releases](https://github.com/duckdb/duckdb/releases)
and put `libduckdb.so` (Linux) / `duckdb.dll` (Windows) anywhere below. **Tested against v1.4.1
(the DuckDB 1.4 LTS line).** The module does not check the version it loads: if you use another one, run the test suite.

The library is searched, on the first `duckdb.open`, in this order:

1. the path given to `duckdb.library(path)` (call it before the first `open`; returns the version),
2. the `LUA_DUCKDB_LIB` environment variable (a file path),
3. the directories of `package.cpath` (so: next to `luaduckdb.so`),
4. the system loader's default (`libduckdb.so`, `duckdb.dll`).

`duckdb.library_version()` returns the loaded engine's version string. If nothing is found the
error lists every path tried.

### 2. The module

Download a release archive for your Lua version, or build it (no DuckDB files needed to build):

```sh
cargo build --release                                          # Lua 5.4 (default)
cargo build --release --no-default-features --features lua53   # lua51 … lua55
cp target/release/libluaduckdb.so luaduckdb.so               # then: require("luaduckdb")
LUA_DUCKDB_LIB=/path/to/libduckdb.so lua tests/test.lua "./target/release/lib?.so"
```

Release archives are named `luaduckdb-lua5.X-<os>-<arch>` (Linux x64 and Windows x64; DuckDB
publishes no 32-bit Windows library). `tests/fixtures/sample.duckdb` was produced by the Python
`duckdb` package (`tests/make_fixture.py`).

## API

```lua
local db = duckdb.open([path [, opts]])     -- nil / ":memory:" = in memory
```

`opts`: `readonly = true`, `threads = n`, `memory_limit = "2GB"`, and `config = { name = value }`
for any other [DuckDB setting](https://duckdb.org/docs/stable/configuration/overview). Unknown
options and settings are errors.

| Database `db` | |
|---|---|
| `db:exec(sql [, params])` | runs the statement(s) and returns the affected row count of the last one. Without `params` it may be a `;`-separated script |
| `db:query(sql [, params])` | a **result** (below) |
| `db:data(sql [, params [, opts]])` | a **data object** directly |
| `db:rows(sql [, params [, opts]])` | iterator of rows keyed by column name |
| `db:urows(sql [, params [, opts]])` | iterator of positional values: `for id, name in db:urows(...)` |
| `db:prepare(sql)` | a **statement** |
| `db:appender(table [, { columns = {…} }])` | an **appender** |
| `db:insert(table, data [, opts])` | bulk-appends Lua data to an existing table, returns the row count |
| `db:register(name, data [, opts])` | creates or replaces a table from Lua data (types inferred), returns the row count |
| `db:interrupt()`, `db:close()` | `close` is also run on garbage collection and releases the database file; using a closed database is an error. Close or drop statements and appenders too: while one is alive DuckDB keeps the file locked (matters on Windows) |

`params` is an array for `?` placeholders (`{ 30, "Ada" }`; a hole such as `{ nil, 5 }` binds NULL,
only trailing `nil`s cannot be expressed) or a table for `$name` placeholders
(`{ who = "Ada" }`). Bind `nil`, booleans, integers (BIGINT), floats (DOUBLE) and strings (VARCHAR,
or BLOB when the string is not valid UTF-8); put a cast in the SQL for anything else.

Read options (`opts`, for `data`, `rows`, `urows` and `result:data()`): `dates = "iso"` (default) or
`"raw"`, `plain = true` (bare row tables), `columnar = true` (`{ column = {…}, n = rowcount }`).

| Result `res` | |
|---|---|
| `res.columns`, `res.types`, `res.nrows`, `res.ncols`, `#res`, `res.changes` | column names, DuckDB type names, row and column counts, rows changed |
| `res:data([opts])`, `res:rows([opts])`, `res:urows([opts])` | as above; may be called repeatedly |

| Statement `st` | |
|---|---|
| `st.nparams`, `st.param_names` | |
| `st:query([params])`, `st:run([params])` | a result / the affected row count |
| `st:close()` | |

| Appender `app` | |
|---|---|
| `app:append(v1, v2, …)` | appends one complete row (values in column order) |
| `app:flush()`, `app:close()` | `close` flushes and reports errors |

Duplicate result column names are made unique (`a`, `a_2`). Table names may be schema-qualified
(`"main.t"`). Errors are raised as Lua errors carrying DuckDB's own message.

## Data objects

Anything that yields rows returns the same shape lua-xlsx sheets and lua-parquet reads have:

```lua
data[row].header   data[row][col_n]     -- by header or 1-based column number
#data  data.headers  data.nrows  data.ncols
data:totable()                          -- plain rows keyed by header (no metatables)
data:col(name|n)  data:row(i)  data:value(row, name|n)  data:rows()
```

`ipairs`/`pairs` work, `pairs(row)` yields only non-null values, and null is `nil`, never a
sentinel. `duckdb.data(records [, headers])` wraps your own plain records the same way (header order:
the argument, else `records.headers`, else the sorted union of keys); the input is not modified.

### Loading Lua data into DuckDB

`insert` and `register` take a plain array of records, a data object, or any userdata that has
`:totable()` and `.headers` (a lua-xlsx sheet opened with `headers = true`); it is duck-typed, no
sibling library is required. Column order is `opts.columns`, else `data.headers`, else the sorted
keys. A userdata without headers needs `opts.columns`.

* `insert(table, data, { columns = … })` appends into an existing table, so DuckDB casts values to
  the table's column types (ISO date strings into a `DATE` column, and so on). Columns you leave out
  take their defaults.
* `register(name, data, { columns = …, schema = { col = "DATE" } })` runs
  `CREATE OR REPLACE TABLE` first. Types are inferred per column: boolean → `BOOLEAN`, integers →
  `BIGINT`, any float (or an integer/float mix) → `DOUBLE`, strings → `VARCHAR`, an all-`nil`
  column → `VARCHAR`. A column mixing other kinds is an error (`mixed value types in column 'x';
  set opts.schema`). `schema` values are SQL type names.

## Values

| DuckDB | Lua |
|---|---|
| BOOLEAN | boolean |
| TINYINT … BIGINT, UTINYINT … UINTEGER | integer |
| UBIGINT, HUGEINT, UHUGEINT | integer when it fits in int64, else float |
| FLOAT, DOUBLE | float |
| DECIMAL | integer (scale 0); float when exact (up to 2^53 unscaled digits); otherwise the exact decimal string |
| VARCHAR, ENUM, UUID | string |
| BLOB | string (raw bytes) |
| DATE | `"2024-01-31"` (`"infinity"` / `"-infinity"`) |
| TIME, TIME_NS | `"13:30:00"` (fraction only when non-zero) |
| TIME_TZ | `"13:30:00+01"` |
| TIMESTAMP, TIMESTAMP_S/MS/NS | `"2024-01-31T13:30:00"` (fraction only when non-zero) |
| TIMESTAMPTZ | `"2024-01-31T13:30:00Z"` (UTC) |
| INTERVAL | `"1 year 2 months 3 days 04:00:00"` |
| LIST, ARRAY | array |
| STRUCT | table keyed by field name |
| MAP | table keyed by the map keys |
| UNION | the active member's value |
| NULL | `nil` |
| BIT, BIGNUM and other types | error naming the type; cast in SQL (`::VARCHAR`) |

`dates = "raw"` returns DATE as days since the epoch, timestamps as epoch microseconds (all
variants), TIME as microseconds since midnight. Whole numbers are Lua integers (Lua 5.3+; on 5.1 and
5.2 every number is a double).

## ETL: SQL where SQL is best, Lua where Lua is

DuckDB reads and writes Parquet, CSV, JSON and Excel itself (the libduckdb release has those
extensions built in), so file conversion needs no other library:

```lua
db:exec("create table s as select * from read_xlsx('report.xlsx', sheet = 'Sales', range = 'A3:D100')")
local d = db:data("select * from s")                        -- to Lua
for _, r in ipairs(d) do r.region = r.region:upper() end    -- Lua logic
db:register("s2", d)                                        -- and back to SQL
db:exec("copy s2 to 'out.parquet' (format parquet)")        -- DuckDB writes the Parquet
```

### Working with lua-xlsx and lua-parquet

The libraries are standalone and only agree on the data-object shape.

```lua
-- lua-xlsx sheet -> DuckDB
db:register("people", xlsx.open("report.xlsx"):sheet("People", { headers = true, range = "A3:D6" }))

-- DuckDB -> lua-parquet
local bytes = parquet.dump(db:data("select * from people"))

-- lua-parquet -> DuckDB
db:register("pq", parquet.open("p.parquet"):read())
```

The test suite checks the xlsx → DuckDB and parquet → DuckDB → parquet directions against real
builds of both libraries when run as
`lua tests/test.lua "./target/release/lib?.so;/path/to/lib?.so" tests/fixtures sample.xlsx sample.parquet`
(with `xlsx` and `parquet` modules on the cpath). Their fixtures are the ones in those repositories.

## Bumping DuckDB (v2)

The C API in this module is the v1.x one, including `duckdb_result_get_chunk` /
`duckdb_result_chunk_count`, which DuckDB marks as superseded. DuckDB 2.0 revamps the C API, so a
move to v2 is not a version-number change: the function table in `src/ffi.rs` and the result and
vector handling in `src/conn.rs` and `src/decode.rs` have to be checked against the v2 header, and
the signatures re-verified. The plan is to bump when the v2 C API is stable and its releases are
available; until then v1.4 (the LTS line) is the supported engine. The pinned version lives in
`.github/workflows/*.yml` (`DUCKDB_VERSION`) and the "Tested against" note above.

## Limitations (v0.1)

* **Only libduckdb 1.4.1 has been run.** Other 1.x versions are untested; 2.x is expected to need code changes (above).
* **Tested** (the full test script, run by CI on GitHub Actions or locally): Lua 5.5 on Linux x64 and on Windows x64, Lua 5.4 and 5.3 on Linux x64. The Windows run uses a Lua 5.5 built with MSVC (`lua55.dll` + `lua.exe`) and the official `duckdb.dll`; a MinGW- or otherwise-built Lua on Windows is untested.
* **Built but never executed:** Lua 5.1 and 5.2 (all platforms) and the release archives' Windows builds for them. macOS and ARM are not built.
* The release profile deliberately does not use `panic = "abort"`: with an MSVC-built Lua, Lua errors unwind through Rust frames and abort mode kills the process (found by the Windows 5.5 test run).
* Results are fully materialised in memory; there is no streaming and no row-by-row cursor.
* `insert` / `register` accept scalar values only (nil, boolean, number, string); nested tables are an error. Read them back as arrays and structs, but write them from SQL (`json`, `list_value`, …).
* One connection per `open`; no extra connections, no user-defined functions, no Arrow interface, no `__close` metamethod (call `db:close()`).
* Lua values can only be bound as BIGINT, DOUBLE, BOOLEAN, VARCHAR, BLOB or NULL; use SQL casts for dates and the like.
* `TIME_NS` values are formatted to nanoseconds but `dates = "raw"` returns microseconds.
* `DECIMAL` and 64-bit unsigned values beyond 2^53 are inexact as floats (decimals fall back to strings).
* `duckdb.library(path)` must come before the first `open`. Excel and other extensions beyond the built-in set need `INSTALL` and network access.
