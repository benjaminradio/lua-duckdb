//! DuckDB result vectors -> Lua values.

use std::ffi::{c_char, CStr};

use mlua::{Lua, Result, Table, Value};

use crate::convert as cv;
use crate::err;
use crate::ffi::{Api, Handle};

// duckdb_type ids
const BOOLEAN: u32 = 1;
const TINYINT: u32 = 2;
const SMALLINT: u32 = 3;
const INTEGER: u32 = 4;
const BIGINT: u32 = 5;
const UTINYINT: u32 = 6;
const USMALLINT: u32 = 7;
const UINTEGER: u32 = 8;
const UBIGINT: u32 = 9;
const FLOAT: u32 = 10;
const DOUBLE: u32 = 11;
const TIMESTAMP: u32 = 12;
const DATE: u32 = 13;
const TIME: u32 = 14;
const INTERVAL: u32 = 15;
const HUGEINT: u32 = 16;
const VARCHAR: u32 = 17;
const BLOB: u32 = 18;
const DECIMAL: u32 = 19;
const TIMESTAMP_S: u32 = 20;
const TIMESTAMP_MS: u32 = 21;
const TIMESTAMP_NS: u32 = 22;
const ENUM: u32 = 23;
const LIST: u32 = 24;
const STRUCT: u32 = 25;
const MAP: u32 = 26;
const UUID: u32 = 27;
const UNION: u32 = 28;
const TIME_TZ: u32 = 30;
const TIMESTAMP_TZ: u32 = 31;
const UHUGEINT: u32 = 32;
const ARRAY: u32 = 33;
const SQLNULL: u32 = 36;
const TIME_NS: u32 = 39;

pub fn type_name(id: u32) -> &'static str {
    match id {
        BOOLEAN => "BOOLEAN",
        TINYINT => "TINYINT",
        SMALLINT => "SMALLINT",
        INTEGER => "INTEGER",
        BIGINT => "BIGINT",
        UTINYINT => "UTINYINT",
        USMALLINT => "USMALLINT",
        UINTEGER => "UINTEGER",
        UBIGINT => "UBIGINT",
        FLOAT => "FLOAT",
        DOUBLE => "DOUBLE",
        TIMESTAMP => "TIMESTAMP",
        DATE => "DATE",
        TIME => "TIME",
        INTERVAL => "INTERVAL",
        HUGEINT => "HUGEINT",
        VARCHAR => "VARCHAR",
        BLOB => "BLOB",
        DECIMAL => "DECIMAL",
        TIMESTAMP_S => "TIMESTAMP_S",
        TIMESTAMP_MS => "TIMESTAMP_MS",
        TIMESTAMP_NS => "TIMESTAMP_NS",
        ENUM => "ENUM",
        LIST => "LIST",
        STRUCT => "STRUCT",
        MAP => "MAP",
        UUID => "UUID",
        UNION => "UNION",
        29 => "BIT",
        TIME_TZ => "TIME_TZ",
        TIMESTAMP_TZ => "TIMESTAMP_TZ",
        UHUGEINT => "UHUGEINT",
        ARRAY => "ARRAY",
        35 => "BIGNUM",
        SQLNULL => "NULL",
        TIME_NS => "TIME_NS",
        _ => "UNKNOWN",
    }
}

/// Owned logical type, destroyed on drop.
struct LType<'a> {
    api: &'a Api,
    h: Handle,
}

impl<'a> LType<'a> {
    fn of(api: &'a Api, vec: Handle) -> LType<'a> {
        LType {
            api,
            h: unsafe { (api.duckdb_vector_get_column_type)(vec) },
        }
    }
    fn id(&self) -> u32 {
        unsafe { (self.api.duckdb_get_type_id)(self.h) }
    }
}

impl Drop for LType<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.duckdb_destroy_logical_type)(&mut self.h) }
    }
}

pub struct Decoder<'a> {
    pub api: &'a Api,
    pub lua: &'a Lua,
    /// `dates = "raw"`: numeric days / epoch microseconds instead of ISO strings.
    pub raw: bool,
}

#[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
pub fn int_value(v: i64) -> Value {
    match mlua::Integer::try_from(v) {
        Ok(i) => Value::Integer(i),
        Err(_) => Value::Number(v as f64),
    }
}

fn big_value(v: i128) -> Value {
    match i64::try_from(v) {
        Ok(i) => int_value(i),
        Err(_) => Value::Number(v as f64),
    }
}

unsafe fn take_cstr(api: &Api, p: *mut c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = CStr::from_ptr(p).to_string_lossy().into_owned();
    (api.duckdb_free)(p as *mut _);
    s
}

impl Decoder<'_> {
    fn text(&self, s: String) -> Result<Value> {
        Ok(Value::String(self.lua.create_string(s)?))
    }

    /// Decode `n` rows of `vec` into Lua values (`nil` for NULL).
    pub fn vector(&self, vec: Handle, n: usize) -> Result<Vec<Value>> {
        let api = self.api;
        let lt = LType::of(api, vec);
        let id = lt.id();
        let mut out: Vec<Value> = Vec::with_capacity(n);
        if id == SQLNULL {
            out.resize(n, Value::Nil);
            return Ok(out);
        }
        let validity = unsafe { (api.duckdb_vector_get_validity)(vec) };
        let valid = |i: usize| -> bool {
            validity.is_null() || unsafe { *validity.add(i / 64) >> (i % 64) & 1 == 1 }
        };
        let data = unsafe { (api.duckdb_vector_get_data)(vec) } as *const u8;

        macro_rules! fixed {
            ($t:ty, |$v:ident| $e:expr) => {{
                let p = data as *const $t;
                for i in 0..n {
                    if valid(i) {
                        let $v: $t = unsafe { p.add(i).read_unaligned() };
                        out.push($e);
                    } else {
                        out.push(Value::Nil);
                    }
                }
            }};
        }

        match id {
            BOOLEAN => fixed!(u8, |v| Value::Boolean(v != 0)),
            TINYINT => fixed!(i8, |v| int_value(v as i64)),
            SMALLINT => fixed!(i16, |v| int_value(v as i64)),
            INTEGER => fixed!(i32, |v| int_value(v as i64)),
            BIGINT => fixed!(i64, |v| int_value(v)),
            UTINYINT => fixed!(u8, |v| int_value(v as i64)),
            USMALLINT => fixed!(u16, |v| int_value(v as i64)),
            UINTEGER => fixed!(u32, |v| int_value(v as i64)),
            UBIGINT => fixed!(u64, |v| big_value(v as i128)),
            FLOAT => fixed!(f32, |v| Value::Number(v as f64)),
            DOUBLE => fixed!(f64, |v| Value::Number(v)),
            DATE => {
                let p = data as *const i32;
                for i in 0..n {
                    out.push(if !valid(i) {
                        Value::Nil
                    } else {
                        let d = unsafe { p.add(i).read_unaligned() };
                        if self.raw {
                            int_value(d as i64)
                        } else if d == i32::MAX {
                            self.text("infinity".into())?
                        } else if d == -i32::MAX {
                            self.text("-infinity".into())?
                        } else {
                            self.text(cv::fmt_date(d as i64))?
                        }
                    });
                }
            }
            TIMESTAMP | TIMESTAMP_TZ | TIMESTAMP_S | TIMESTAMP_MS | TIMESTAMP_NS => {
                let per_sec: i64 = match id {
                    TIMESTAMP_S => 1,
                    TIMESTAMP_MS => 1_000,
                    TIMESTAMP_NS => 1_000_000_000,
                    _ => 1_000_000,
                };
                let p = data as *const i64;
                for i in 0..n {
                    out.push(if !valid(i) {
                        Value::Nil
                    } else {
                        let v = unsafe { p.add(i).read_unaligned() };
                        if self.raw {
                            // Epoch microseconds, whatever the stored unit.
                            int_value(match per_sec {
                                1 => v.saturating_mul(1_000_000),
                                1_000 => v.saturating_mul(1_000),
                                1_000_000_000 => v / 1_000,
                                _ => v,
                            })
                        } else if v == i64::MAX {
                            self.text("infinity".into())?
                        } else if v == -i64::MAX {
                            self.text("-infinity".into())?
                        } else {
                            let mut s = cv::fmt_timestamp(v, per_sec);
                            if id == TIMESTAMP_TZ {
                                s.push('Z');
                            }
                            self.text(s)?
                        }
                    });
                }
            }
            TIME => fixed!(i64, |v| if self.raw {
                int_value(v)
            } else {
                self.text(cv::fmt_time(v))?
            }),
            TIME_NS => fixed!(i64, |v| if self.raw {
                int_value(v / 1_000)
            } else {
                let s = cv::fmt_timestamp(v, 1_000_000_000);
                self.text(s.split_once('T').map(|x| x.1).unwrap_or("").to_string())?
            }),
            TIME_TZ => fixed!(u64, |v| self.text(cv::fmt_time_tz(v))?),
            INTERVAL => {
                let p = data as *const [i64; 2];
                for i in 0..n {
                    out.push(if !valid(i) {
                        Value::Nil
                    } else {
                        let w = unsafe { p.add(i).read_unaligned() };
                        let months = (w[0] & 0xFFFF_FFFF) as u32 as i32;
                        let days = ((w[0] >> 32) & 0xFFFF_FFFF) as u32 as i32;
                        self.text(cv::fmt_interval(months, days, w[1]))?
                    });
                }
            }
            HUGEINT => fixed!([u64; 2], |v| big_value(cv::hugeint(v[0], v[1] as i64))),
            UHUGEINT => fixed!([u64; 2], |v| {
                let u = cv::uhugeint(v[0], v[1]);
                match i64::try_from(u) {
                    Ok(i) => int_value(i),
                    Err(_) => Value::Number(u as f64),
                }
            }),
            UUID => fixed!([u64; 2], |v| self.text(cv::fmt_uuid(v[0], v[1] as i64))?),
            VARCHAR | BLOB => {
                let p = data as *const [u8; 16];
                for i in 0..n {
                    out.push(if !valid(i) {
                        Value::Nil
                    } else {
                        let s = unsafe { p.add(i).read_unaligned() };
                        let len = u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize;
                        let bytes: &[u8] = if len <= 12 {
                            &s[4..4 + len]
                        } else {
                            let ptr = usize::from_le_bytes(s[8..16].try_into().unwrap());
                            unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }
                        };
                        Value::String(self.lua.create_string(bytes)?)
                    });
                }
            }
            DECIMAL => {
                let scale = unsafe { (api.duckdb_decimal_scale)(lt.h) } as u32;
                let internal = unsafe { (api.duckdb_decimal_internal_type)(lt.h) };
                let one = |u: i128| -> Result<Value> {
                    if scale == 0 {
                        return Ok(big_value(u));
                    }
                    if u.unsigned_abs() < (1u128 << 53) && scale <= 22 {
                        Ok(Value::Number(u as f64 / 10f64.powi(scale as i32)))
                    } else {
                        self.text(cv::fmt_decimal(u, scale))
                    }
                };
                for i in 0..n {
                    if !valid(i) {
                        out.push(Value::Nil);
                        continue;
                    }
                    let u: i128 = unsafe {
                        match internal {
                            SMALLINT => (data as *const i16).add(i).read_unaligned() as i128,
                            INTEGER => (data as *const i32).add(i).read_unaligned() as i128,
                            BIGINT => (data as *const i64).add(i).read_unaligned() as i128,
                            _ => {
                                let w = (data as *const [u64; 2]).add(i).read_unaligned();
                                cv::hugeint(w[0], w[1] as i64)
                            }
                        }
                    };
                    out.push(one(u)?);
                }
            }
            ENUM => {
                let internal = unsafe { (api.duckdb_enum_internal_type)(lt.h) };
                let size = unsafe { (api.duckdb_enum_dictionary_size)(lt.h) } as u64;
                let dict: Vec<String> = (0..size)
                    .map(|k| unsafe { take_cstr(api, (api.duckdb_enum_dictionary_value)(lt.h, k)) })
                    .collect();
                for i in 0..n {
                    if !valid(i) {
                        out.push(Value::Nil);
                        continue;
                    }
                    let k = unsafe {
                        match internal {
                            UTINYINT => *data.add(i) as usize,
                            USMALLINT => (data as *const u16).add(i).read_unaligned() as usize,
                            _ => (data as *const u32).add(i).read_unaligned() as usize,
                        }
                    };
                    match dict.get(k) {
                        Some(s) => out.push(self.text(s.clone())?),
                        None => return Err(err("corrupt enum value in result")),
                    }
                }
            }
            LIST | MAP => {
                let total = unsafe { (api.duckdb_list_vector_get_size)(vec) } as usize;
                let child = unsafe { (api.duckdb_list_vector_get_child)(vec) };
                let items = self.vector(child, total)?;
                let p = data as *const [u64; 2];
                let is_map = id == MAP;
                for i in 0..n {
                    if !valid(i) {
                        out.push(Value::Nil);
                        continue;
                    }
                    let [off, len] = unsafe { p.add(i).read_unaligned() };
                    let (off, len) = (off as usize, len as usize);
                    let t = self.lua.create_table_with_capacity(len, 0)?;
                    if is_map {
                        for item in &items[off..off + len] {
                            if let Value::Table(e) = item {
                                let k: Value = e.get("key")?;
                                if !matches!(k, Value::Nil) {
                                    t.set(k, e.get::<Value>("value")?)?;
                                }
                            }
                        }
                    } else {
                        for (j, item) in items[off..off + len].iter().enumerate() {
                            t.raw_set(j + 1, item.clone())?;
                        }
                    }
                    out.push(Value::Table(t));
                }
            }
            ARRAY => {
                let size = unsafe { (api.duckdb_array_type_array_size)(lt.h) } as usize;
                let child = unsafe { (api.duckdb_array_vector_get_child)(vec) };
                let items = self.vector(child, n * size)?;
                for i in 0..n {
                    if !valid(i) {
                        out.push(Value::Nil);
                        continue;
                    }
                    let t = self.lua.create_table_with_capacity(size, 0)?;
                    for (j, item) in items[i * size..(i + 1) * size].iter().enumerate() {
                        t.raw_set(j + 1, item.clone())?;
                    }
                    out.push(Value::Table(t));
                }
            }
            STRUCT | UNION => {
                let count = unsafe { (api.duckdb_struct_type_child_count)(lt.h) };
                let mut names = Vec::new();
                let mut cols = Vec::new();
                for c in 0..count {
                    names.push(unsafe {
                        take_cstr(api, (api.duckdb_struct_type_child_name)(lt.h, c))
                    });
                    let child = unsafe { (api.duckdb_struct_vector_get_child)(vec, c) };
                    cols.push(self.vector(child, n)?);
                }
                for i in 0..n {
                    if !valid(i) {
                        out.push(Value::Nil);
                        continue;
                    }
                    if id == UNION {
                        // child 0 is the tag; members follow.
                        let tag = match &cols[0][i] {
                            Value::Integer(t) => *t as usize,
                            _ => 0,
                        };
                        out.push(
                            cols.get(tag + 1)
                                .map(|c| c[i].clone())
                                .unwrap_or(Value::Nil),
                        );
                    } else {
                        let t: Table = self.lua.create_table_with_capacity(0, names.len())?;
                        for (c, name) in names.iter().enumerate() {
                            if !matches!(cols[c][i], Value::Nil) {
                                t.set(name.as_str(), cols[c][i].clone())?;
                            }
                        }
                        out.push(Value::Table(t));
                    }
                }
            }
            other => {
                return Err(err(format!(
                    "unsupported DuckDB type {} in result; cast the column to VARCHAR in SQL",
                    type_name(other)
                )))
            }
        }
        Ok(out)
    }
}
