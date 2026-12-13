-- Usage: lua tests/test.lua [cpath-pattern] [fixtures-dir] [xlsx-fixture] [parquet-fixture]
--   e.g. LUA_DUCKDB_LIB=/path/to/libduckdb.so lua tests/test.lua "./target/release/lib?.so"
-- libduckdb is found through LUA_DUCKDB_LIB, next to the module, or the system loader.
if arg[1] then package.cpath = arg[1] .. ";" .. package.cpath end
local fixtures = arg[2] or "tests/fixtures"
local duckdb = require("duckdb_lua")

local passed = 0
local function eq(got, want, msg)
  if got ~= want then
    error(("%s: expected %s, got %s"):format(msg or "assertion", tostring(want), tostring(got)), 2)
  end
  passed = passed + 1
end
local function near(got, want, msg)
  if type(got) ~= "number" or math.abs(got - want) > 1e-9 * math.max(1, math.abs(want)) then
    error(("%s: expected ~%s, got %s"):format(msg or "assertion", tostring(want), tostring(got)), 2)
  end
  passed = passed + 1
end
local function fails(fn, pattern, msg)
  local ok, e = pcall(fn)
  if ok then error((msg or "expected an error") .. " but call succeeded", 2) end
  if pattern and not tostring(e):find(pattern, 1, true) then
    error(("%s: error %q does not contain %q"):format(msg or "error", tostring(e), pattern), 2)
  end
  passed = passed + 1
end

-- module -----------------------------------------------------------------------
eq(type(duckdb._VERSION), "string")
eq(duckdb.library_version():match("^v%d+%.%d+") ~= nil, true, "library version")
fails(function() duckdb.open(nil, { bogus = 1 }) end, "unknown option 'bogus'")
fails(function() duckdb.open(fixtures .. "/does-not-exist.duckdb", { readonly = true }) end, "cannot open")
fails(function() duckdb.library(fixtures .. "/nope.so") end, "already loaded")

-- reading a database written by the Python duckdb package ---------------------
local db = duckdb.open(fixtures .. "/sample.duckdb", { readonly = true })
local t = db:data("select * from types order by id")
eq(#t, 2); eq(t.nrows, 2); eq(t.ncols, 26)
eq(t.headers[1], "id"); eq(t.headers[26], "arr")
local r = t[1]
eq(r.id, 1); eq(math.type(r.id), "integer")
eq(r.b, true); eq(t[2].b, false)
eq(r.i8, -8); eq(r.i16, 300); eq(r.i32, 70000); eq(r.i64, 5000000000)
eq(r.u8, 200); eq(r.u16, 60000); eq(r.u32, 4000000000)
eq(math.type(r.u64), "float"); near(r.u64, 18446744073709551615)
eq(math.type(r.hugeint), "float"); near(r.hugeint, 1.7014118346046923e38)
eq(r.f32, 1.5); eq(r.f64, 2.25); eq(math.type(r.f64), "float")
eq(r.dec, 123.45); eq(math.type(r.dec), "float")
eq(r.s, "Ada"); eq(r.blob, "\0\1\255")
eq(r.d, "2024-01-31"); eq(r.t, "13:30:00"); eq(r.ts, "2024-01-31T13:30:00")
eq(r.tstz, "2024-01-31T13:30:00Z")
eq(r.iv, "1 year 2 months 3 days 04:00:00")
eq(r.uid, "12345678-9abc-def0-b0c8-8b4ba55dba5c")
eq(#r.lst, 3); eq(r.lst[3], 3)
eq(r.st.x, 1); eq(r.st.y, "p")
eq(r.mp.k, 7)
eq(#r.arr, 2); eq(r.arr[2], 20)
-- nulls are nil, never a sentinel
local nulls = 0
for k in pairs(t[2]) do nulls = nulls + 1 end
eq(nulls, 2, "only id and b are non-null in row 2")
eq(t[2].s, nil); eq(t[2].lst, nil); eq(t[2].st, nil); eq(t[2].d, nil)

local e = db:data("select m from moods")
eq(e[1].m, "ok"); eq(e[2].m, nil); eq(e[3].m, "happy")

local raw = db:data("select d, ts, t from types where id = 1", nil, { dates = "raw" })
eq(raw[1].d, 19753); eq(raw[1].ts, 1706707800000000); eq(raw[1].t, 48600000000)
fails(function() db:data("select 1", nil, { dates = "epoch" }) end, "unknown dates mode")
fails(function() db:data("select 1", nil, { bogus = true }) end, "unknown option 'bogus'")

-- data object shape ------------------------------------------------------------
local p = db:data("select name, age, joined from people order by name")
eq(p.nrows, 3); eq(p.ncols, 3); eq(p.headers[3], "joined")
eq(p[1].name, "Ada"); eq(p[1][1], "Ada"); eq(p[1][2], 36); eq(p[2][3], nil)
eq(#p[1], 3)
eq(p:value(2, "name"), "Grace"); eq(p:value(2, 1), "Grace")
eq(p:col("age")[1], 36); eq(p:col(1)[3], "Linus"); eq(p:row(2).name, "Grace")
fails(function() p:col("nope") end, "no column named 'nope'")
local seen = 0
for row in p:rows() do seen = seen + 1 end
eq(seen, 3)
local n = 0
for i, row in ipairs(p) do n = n + 1 end
eq(n, 3)
local keys = 0
for k in pairs(p[2]) do eq(type(k), "string"); keys = keys + 1 end
eq(keys, 2, "Grace has a null joined")
local plain = p:totable()
eq(getmetatable(plain[1]), nil); eq(plain[1][1], nil); eq(plain[1].name, "Ada")
eq(getmetatable(db:data("select * from people", nil, { plain = true })[1]), nil)
local col = db:data("select name, age from people order by name", nil, { columnar = true })
eq(col.n, 3); eq(col.name[2], "Grace"); eq(col.age[3], nil); eq(col.age[1], 36)

-- results, iterators, duplicate names ------------------------------------------
local res = db:query("select name, age as years from people order by name")
eq(#res, 3); eq(res.nrows, 3); eq(res.ncols, 2)
eq(res.columns[2], "years"); eq(res.types[1], "VARCHAR"); eq(res.types[2], "INTEGER")
local names = {}
for row in res:rows() do names[#names + 1] = row.name end
eq(table.concat(names, ","), "Ada,Grace,Linus")
local sum = 0
for name, years in res:urows() do sum = sum + (years or 0) end
eq(sum, 81)
for id, name in db:urows("select 7, 'x'") do eq(id, 7); eq(name, "x") end
local dup = db:data("select 1 as a, 2 as a")
eq(dup.headers[1], "a"); eq(dup.headers[2], "a_2"); eq(dup[1].a_2, 2)
eq(db:data("select 1 where false").nrows, 0)

-- parameters and prepared statements -------------------------------------------
local q = db:data("select name from people where age > ? and name <> ?", { 30, "Grace" })
eq(#q, 1); eq(q[1].name, "Ada")
local named = db:data("select $who as w, $n + 1 as m", { who = "Ada", n = 41 })
eq(named[1].w, "Ada"); eq(named[1].m, 42)
local holes = db:data("select ? is null as a, ?::INTEGER as b", { nil, 5 })
eq(holes[1].a, true, "a hole binds NULL"); eq(holes[1].b, 5)
eq(db:data("select ?::DOUBLE as x", { 1.5 })[1].x, 1.5)
eq(db:data("select ?::BOOLEAN as x", { true })[1].x, true)
eq(db:data("select octet_length(?::BLOB) as n", { "\xff\xfe" })[1].n, 2, "invalid UTF-8 binds as BLOB")
local st = db:prepare("select name from people where age >= ? order by name")
eq(st.nparams, 1)
eq(#st:query({ 40 }), 1); eq(st:query({ 36 }):data()[2].name, "Grace")
st:close()
fails(function() st:query({ 1 }) end, "statement is closed")
fails(function() db:data("select ?", { {} }) end, "cannot bind table")
fails(function() db:data("select $a", { b = 1 }) end, "no parameter named '$b'")
fails(function() db:data("select ?", { 1, a = 2 }) end, "mix positional and named")
fails(function() db:data("select ?", 5) end, "parameters must be a table")
fails(function() db:data("select ?, ?", { 1 }) end, nil)

-- errors -----------------------------------------------------------------------
fails(function() db:exec("selec 1") end, "syntax error")
fails(function() db:exec("select * from nosuchtable") end, "nosuchtable")
fails(function() db:exec("select 1\0") end, "NUL")
db:close()
fails(function() db:exec("select 1") end, "database is closed")
db:close() -- closing twice is harmless

-- writing: exec, appender, insert, register (in-memory) -----------------------
local m = duckdb.open()
eq(m:exec("create table t(id integer, name varchar, d date, ts timestamp, n decimal(8,2))"), 0)
eq(m:exec("insert into t values (1, 'a', '2024-01-31', '2024-01-31 13:30:00', 1.5), (2, 'b', null, null, null)"), 2)
eq(m:exec("update t set name = 'z' where id = 2"), 1)
eq(m:exec("create table u(x int); insert into u values (1),(2),(3)"), 3, "multi-statement script")

local app = m:appender("t")
app:append(3, "c", "2024-02-29", "2024-02-29 01:02:03", 2.25)
app:append(4, nil, nil, nil, nil)
app:close()
local got = m:data("select * from t order by id")
eq(got.nrows, 4); eq(got[3].name, "c"); eq(got[3].d, "2024-02-29"); eq(got[3].ts, "2024-02-29T01:02:03")
eq(got[3].n, 2.25); eq(got[4].name, nil)
fails(function() app:append(1) end, "appender is closed")
fails(function() m:appender("nosuch") end, "cannot append to 'nosuch'")

-- insert from Lua records (with casts into the table's column types, partial column list)
local n1 = m:insert("t", {
  { id = 10, name = "x", d = "2025-01-02" },
  { id = 11, name = "y", ts = "2025-01-02T03:04:05" },
}, { columns = { "id", "name", "d", "ts" } })
eq(n1, 2)
local ins = m:data("select * from t where id >= 10 order by id")
eq(ins[1].d, "2025-01-02"); eq(ins[1].ts, nil); eq(ins[2].ts, "2025-01-02T03:04:05"); eq(ins[2].d, nil)
-- a data object goes straight back in, order taken from its headers
local back = m:data("select id, name from t where id < 3 order by id")
m:exec("create table copy(id integer, name varchar)")
eq(m:insert("copy", back), 2)
eq(m:data("select name from copy order by id")[2].name, "z")
fails(function() m:insert("copy", { { id = 1, name = {} } }, { columns = { "id", "name" } }) end, "nested values")
fails(function() m:insert("copy", { { id = 1 } }, { columns = { "id", "nope" } }) end, "no column named 'nope'")
fails(function() m:insert("copy", { { id = 1 } }, { bogus = 1 }) end, "unknown option 'bogus'")
fails(function() m:insert("copy", 5) end, "must be an array of records")
fails(function() m:insert("copy", {}) end, "no columns")
eq(m:data("select count(*) as c from copy")[1].c, 2, "failed inserts leave no partial rows")

-- register: create-or-replace with inferred types
local reg = {
  { id = 1, name = "alpha", score = 1.5, ok = true,  big = 5000000000 },
  { id = 2, name = "beta",  score = 2,   ok = false },
  { id = 3, score = nil },
}
eq(m:register("reg", reg), 3)
local rt = m:query("select * from reg order by id")
eq(table.concat(rt.types, ","), "BIGINT,BIGINT,VARCHAR,BOOLEAN,DOUBLE")
local rr = rt:data()
eq(rr.headers[1], "big", "default column order is the sorted keys")
eq(rr[1].name, "alpha"); eq(rr[2].score, 2.0); eq(math.type(rr[2].score), "float"); eq(rr[3].name, nil)
eq(rr[1].big, 5000000000)
eq(m:register("reg", { { a = 1 } }), 1, "register replaces")
eq(m:data("select * from reg").ncols, 1)
-- explicit order, schema overrides, schema-qualified names
m:exec("create schema s")
m:register("s.dates", { { k = 1, day = "2024-01-31", ts = "2024-01-31T13:30:00" } }, {
  columns = { "k", "day", "ts" }, schema = { day = "DATE", ts = "TIMESTAMP" },
})
local dd = m:data("select * from s.dates")
eq(dd.headers[2], "day"); eq(dd[1].day, "2024-01-31"); eq(dd[1].ts, "2024-01-31T13:30:00")
fails(function() m:register("bad", { { a = 1 }, { a = "x" } }) end, "mixed value types in column 'a'")
fails(function() m:register("bad", { { a = "\xff" } }) end, "non-UTF-8")
fails(function() m:register("bad", { { a = {} } }) end, "nested values")
fails(function() m:register("bad", { { a = 1 } }, { schema = { zzz = "DATE" } }) end, "unknown column 'zzz'")
fails(function() m:register("bad", { { a = 1 } }, { schema = { a = "NOTATYPE" } }) end, "NOTATYPE")
eq(m:register("blobs", { { b = "\xff\0" } }, { schema = { b = "BLOB" } }), 1)
eq(m:data("select b from blobs")[1].b, "\xff\0")

-- duckdb.data: wrap plain records
local w = duckdb.data({ { b = 1, a = 2 }, { a = 3 } })
eq(w.headers[1], "a"); eq(w.ncols, 2); eq(w[1][1], 2); eq(w[2].b, nil); eq(w:col("a")[2], 3)
eq(duckdb.data({ { b = 1, a = 2 } }, { "b", "a" }).headers[1], "b")
eq(duckdb.data({ { b = 1 }, headers = { "b" } }).ncols, 1)
fails(function() duckdb.data(5) end, "expects an array of records")

-- ETL: native readers/writers plus Lua logic in between ------------------------
local csv = m:data(("select * from read_csv('%s/people.csv') order by name"):format(fixtures))
eq(csv.nrows, 3); eq(csv[1].name, "Ada"); eq(csv[1].joined, "2024-01-31"); eq(csv[3].age, nil)
local js = m:data(("select * from read_json('%s/people.json') order by name"):format(fixtures))
eq(js[2].name, "Grace"); eq(js[2].joined, nil); eq(js[1].age, 36)
for _, row in ipairs(csv) do row.name = row.name:upper() end   -- Lua step
m:register("people_up", csv)
local pq = os.tmpname() .. ".parquet"
m:exec(("copy (select * from people_up order by name) to '%s' (format parquet)"):format(pq))
local pback = m:data(("select * from read_parquet('%s')"):format(pq))
eq(pback.nrows, 3); eq(pback[1].name, "ADA"); eq(pback[1].joined, "2024-01-31"); eq(pback[2].age, 45)
os.remove(pq)
local js2 = os.tmpname() .. ".json"
m:exec(("copy people_up to '%s' (format json, array true)"):format(js2))
eq(m:data(("select count(*) as c from read_json('%s')"):format(js2))[1].c, 3)
os.remove(js2)
m:close()

-- a database file on disk persists across connections -----------------------
local path = os.tmpname(); os.remove(path)
local f = duckdb.open(path, { threads = 1, memory_limit = "256MB", config = { default_order = "desc" } })
f:register("kv", { { k = "a", v = 1 }, { k = "b", v = 2 } })
eq(f:data("select current_setting('threads') as t")[1].t, 1, "threads option")
eq(f:data("select lower(current_setting('default_order')) as o")[1].o, "desc", "config table")
f:close()
local f2 = duckdb.open(path)
eq(f2:data("select sum(v) as s from kv")[1].s, 3)
f2:close()
fails(function() duckdb.open(path, { readonly = true, config = { nonsense_setting = 1 } }) end, "nonsense_setting")
os.remove(path); os.remove(path .. ".wal")

-- garbage collection of live objects is safe -----------------------------------
do
  local g = duckdb.open()
  local s2 = g:prepare("select 1 as x")
  local r2 = s2:query()
  g:exec("create table gc(x int)")
  local a2 = g:appender("gc")
  a2:append(1)
  g = nil; s2 = nil
  collectgarbage(); collectgarbage()
  eq(r2:data()[1].x, 1)
end

-- optional interop: lua-xlsx (xlsx -> duckdb) and lua-parquet (duckdb -> parquet) ------
local xfix, pfix = arg[3], arg[4]
if xfix then
  local xlsx = require("xlsx")
  local sheet = xlsx.open(xfix):sheet("People", { headers = true, range = "A3:D6" })
  local x = duckdb.open()
  eq(x:register("people", sheet), #sheet)
  local got2 = x:data("select * from people")
  eq(got2.nrows, #sheet); eq(got2.headers[1], sheet.headers[1])
  eq(got2[1][1], sheet[1][1])
  fails(function() x:register("bad", xlsx.open(xfix):sheet("People")) end, "no headers")
  x:close()
end
if pfix then
  local parquet = require("parquet")
  local x = duckdb.open()
  local rows = parquet.open(pfix):read()
  x:register("pq", rows, { columns = { "id", "name" } })
  local back2 = x:data("select * from pq order by id")
  eq(back2.nrows, rows.nrows)
  local bytes = parquet.dump(back2)
  eq(parquet.load(bytes):read()[1].id, rows[1].id)
  x:close()
end

print(("ok: %d assertions passed"):format(passed))
