"""Regenerate the fixtures in tests/fixtures (needs `pip install duckdb==1.4.1`).

sample.duckdb is written by the Python `duckdb` package (a separate build of the engine,
not this Lua binding); people.csv and people.json by the Python standard library.
"""
import csv
import json
import os

import duckdb

here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fixtures")
os.makedirs(here, exist_ok=True)
db_path = os.path.join(here, "sample.duckdb")
if os.path.exists(db_path):
    os.remove(db_path)

con = duckdb.connect(db_path)
con.execute("""
CREATE TABLE types AS SELECT * FROM (VALUES
 (1, TRUE,  -8::TINYINT, 300::SMALLINT, 70000::INTEGER, 5000000000::BIGINT,
  200::UTINYINT, 60000::USMALLINT, 4000000000::UINTEGER, 18446744073709551615::UBIGINT,
  170141183460469231731687303715884105727::HUGEINT, 1.5::FLOAT, 2.25::DOUBLE,
  123.45::DECIMAL(10,2), 'Ada', '\\x00\\x01\\xFF'::BLOB,
  DATE '2024-01-31', TIME '13:30:00', TIMESTAMP '2024-01-31 13:30:00',
  TIMESTAMPTZ '2024-01-31 13:30:00+00', INTERVAL '1 year 2 months 3 days 4 hours',
  '12345678-9abc-def0-b0c8-8b4ba55dba5c'::UUID,
  [1, 2, 3], {'x': 1, 'y': 'p'}, MAP {'k': 7}, [10, 20]::INTEGER[2]),
 (2, FALSE, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL,
  NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL)
) t(id, b, i8, i16, i32, i64, u8, u16, u32, u64, hugeint, f32, f64, dec, s, blob,
    d, t, ts, tstz, iv, uid, lst, st, mp, arr)
""")
con.execute("CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy')")
con.execute("CREATE TABLE moods(m mood)")
con.execute("INSERT INTO moods VALUES ('ok'), (NULL), ('happy')")
con.execute("CREATE TABLE people(name VARCHAR, age INTEGER, joined DATE)")
con.execute("INSERT INTO people VALUES ('Ada', 36, DATE '2024-01-31'), ('Grace', 45, NULL), ('Linus', NULL, DATE '2023-05-01')")
con.close()

rows = [("Ada", 36, "2024-01-31"), ("Grace", 45, ""), ("Linus", "", "2023-05-01")]
with open(os.path.join(here, "people.csv"), "w", newline="") as f:
    w = csv.writer(f)
    w.writerow(["name", "age", "joined"])
    w.writerows(rows)
with open(os.path.join(here, "people.json"), "w") as f:
    json.dump([
        {"name": "Ada", "age": 36, "joined": "2024-01-31"},
        {"name": "Grace", "age": 45, "joined": None},
        {"name": "Linus", "age": None, "joined": "2023-05-01"},
    ], f)
print("fixtures written to", here)
