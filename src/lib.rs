//! `require "duckdb_lua"` -- DuckDB for Lua and Lus, over the prebuilt libduckdb C library.

mod conn;
mod convert;
mod decode;
mod ffi;

use std::ffi::CStr;
use std::path::PathBuf;

use mlua::{Lua, Result, Table, Value};

pub(crate) fn err<S: std::fmt::Display>(msg: S) -> mlua::Error {
    mlua::Error::runtime(msg)
}

/// Directories named by `package.cpath` templates; libduckdb is also searched next to the module.
fn cpath_dirs(lua: &Lua) -> Vec<PathBuf> {
    let cpath: String = lua
        .globals()
        .get::<Table>("package")
        .and_then(|p| p.get::<String>("cpath"))
        .unwrap_or_default();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for tpl in cpath.split(';').filter(|t| !t.is_empty()) {
        let dir = match tpl.rfind(['/', '\\']) {
            Some(i) => &tpl[..i],
            None => ".",
        };
        if dir.contains('?') {
            continue;
        }
        let d = PathBuf::from(dir);
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    dirs
}

fn load_api(lua: &Lua) -> Result<&'static ffi::Api> {
    ffi::api(&cpath_dirs(lua)).map_err(err)
}

fn version_of(api: &ffi::Api) -> String {
    unsafe {
        let p = (api.duckdb_library_version)();
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

fn open(lua: &Lua, (path, opts): (Option<String>, Option<Table>)) -> Result<conn::Db> {
    let api = load_api(lua)?;
    let mut config: Vec<(String, String)> = Vec::new();
    if let Some(o) = opts {
        for pair in o.pairs::<String, Value>() {
            let (k, v) = pair?;
            match k.as_str() {
                "readonly" => {
                    if matches!(v, Value::Boolean(true)) {
                        config.push(("access_mode".into(), "READ_ONLY".into()));
                    }
                }
                "threads" => config.push(("threads".into(), scalar(&v, "threads")?)),
                "memory_limit" => config.push(("memory_limit".into(), scalar(&v, "memory_limit")?)),
                "config" => {
                    let Value::Table(t) = v else {
                        return Err(err("opts.config must be a table of DuckDB settings"));
                    };
                    for pair in t.pairs::<String, Value>() {
                        let (ck, cv) = pair?;
                        config.push((ck.clone(), scalar(&cv, &ck)?));
                    }
                }
                other => {
                    return Err(err(format!(
                        "unknown option '{other}' (valid: readonly, threads, memory_limit, config)"
                    )))
                }
            }
        }
    }
    let path = path.filter(|p| p != ":memory:");
    conn::open(api, path.as_deref(), &config)
}

fn scalar(v: &Value, name: &str) -> Result<String> {
    match v {
        Value::String(s) => Ok(s.to_string_lossy()),
        Value::Integer(i) => Ok(i.to_string()),
        Value::Number(n) => Ok(n.to_string()),
        Value::Boolean(b) => Ok(b.to_string()),
        other => Err(err(format!(
            "option '{name}' must be a string, number or boolean, got {}",
            other.type_name()
        ))),
    }
}

#[mlua::lua_module(name = "duckdb_lua")]
fn module(lua: &Lua) -> Result<Table> {
    let prelude: Table = lua
        .load(include_str!("data.lua"))
        .set_name("=duckdb_lua/data.lua")
        .eval()?;
    lua.set_named_registry_value("duckdb_lua.data", prelude.clone())?;

    let m = lua.create_table()?;
    m.set("_VERSION", env!("CARGO_PKG_VERSION"))?;
    m.set("open", lua.create_function(open)?)?;
    m.set("data", prelude.get::<mlua::Function>("from")?)?;
    // duckdb.library(path): choose the libduckdb file to load (before the first open).
    m.set(
        "library",
        lua.create_function(|lua, path: String| {
            ffi::set_library_path(&path).map_err(err)?;
            Ok(version_of(load_api(lua)?))
        })?,
    )?;
    // duckdb.library_version(): the version string of the loaded libduckdb.
    m.set(
        "library_version",
        lua.create_function(|lua, ()| Ok(version_of(load_api(lua)?)))?,
    )?;
    Ok(m)
}
