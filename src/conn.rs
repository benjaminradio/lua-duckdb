//! Database connection, results, prepared statements and appenders.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;
use std::rc::Rc;

use mlua::{
    Lua, MetaMethod, MultiValue, Result, Table, UserData, UserDataFields, UserDataMethods, Value,
};

use crate::convert::quote_ident;
use crate::decode::{type_name, Decoder};
use crate::err;
use crate::ffi::{Api, DuckResult, Handle, SUCCESS};

fn cstring(s: &str, what: &str) -> Result<CString> {
    CString::new(s).map_err(|_| err(format!("{what} contains a NUL byte")))
}

unsafe fn cstr(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

// ---------------------------------------------------------------------------
// Connection

pub struct Conn {
    api: &'static Api,
    db: Cell<Handle>,
    con: Cell<Handle>,
    closed: Cell<bool>,
}

impl Conn {
    fn handle(&self) -> Result<Handle> {
        if self.closed.get() {
            return Err(err("database is closed"));
        }
        Ok(self.con.get())
    }
    fn close(&self) {
        if !self.closed.replace(true) {
            let mut c = self.con.get();
            unsafe { (self.api.duckdb_disconnect)(&mut c) };
            self.con.set(Handle::NULL);
            // Release the database too, so its file lock is dropped (Windows refuses to
            // reopen a file that is still open in the same process). Statements and appenders
            // that are still alive keep DuckDB's instance, and so the lock, until they are
            // closed or collected.
            let mut d = self.db.replace(Handle::NULL);
            if !d.is_null() {
                unsafe { (self.api.duckdb_close)(&mut d) };
            }
        }
    }
}

impl Drop for Conn {
    fn drop(&mut self) {
        self.close();
    }
}

pub fn open(api: &'static Api, path: Option<&str>, config: &[(String, String)]) -> Result<Db> {
    unsafe {
        let mut cfg = Handle::NULL;
        if (api.duckdb_create_config)(&mut cfg) != SUCCESS {
            return Err(err("cannot create DuckDB configuration"));
        }
        for (k, v) in config {
            let (ck, cv) = (cstring(k, "config key")?, cstring(v, "config value")?);
            if (api.duckdb_set_config)(cfg, ck.as_ptr(), cv.as_ptr()) != SUCCESS {
                (api.duckdb_destroy_config)(&mut cfg);
                return Err(err(format!("invalid DuckDB option '{k}' = '{v}'")));
            }
        }
        let cpath = match path {
            Some(p) => Some(cstring(p, "path")?),
            None => None,
        };
        let mut db = Handle::NULL;
        let mut e: *mut c_char = ptr::null_mut();
        let st = (api.duckdb_open_ext)(
            cpath.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
            &mut db,
            cfg,
            &mut e,
        );
        (api.duckdb_destroy_config)(&mut cfg);
        if st != SUCCESS {
            let msg = cstr(e);
            if !e.is_null() {
                (api.duckdb_free)(e as *mut c_void);
            }
            return Err(err(format!(
                "cannot open '{}': {}",
                path.unwrap_or(":memory:"),
                msg
            )));
        }
        let mut con = Handle::NULL;
        if (api.duckdb_connect)(db, &mut con) != SUCCESS {
            (api.duckdb_close)(&mut db);
            return Err(err("cannot connect to the database"));
        }
        Ok(Db(Rc::new(Conn {
            api,
            db: Cell::new(db),
            con: Cell::new(con),
            closed: Cell::new(false),
        })))
    }
}

// ---------------------------------------------------------------------------
// Options

#[derive(Default, Clone, Copy)]
pub struct ReadOpts {
    pub raw: bool,
    pub plain: bool,
    pub columnar: bool,
}

fn read_opts(o: Option<&Table>) -> Result<ReadOpts> {
    let mut r = ReadOpts::default();
    let Some(o) = o else { return Ok(r) };
    for pair in o.pairs::<String, Value>() {
        let (k, v) = pair?;
        match k.as_str() {
            "plain" => r.plain = truthy(&v),
            "columnar" => r.columnar = truthy(&v),
            "dates" => match &v {
                Value::String(s) if s.as_bytes() == b"iso" => r.raw = false,
                Value::String(s) if s.as_bytes() == b"raw" => r.raw = true,
                other => {
                    return Err(err(format!(
                        "unknown dates mode {} (use \"iso\" or \"raw\")",
                        show(other)
                    )))
                }
            },
            other => {
                return Err(err(format!(
                    "unknown option '{other}' (valid: dates, plain, columnar)"
                )))
            }
        }
    }
    Ok(r)
}

fn truthy(v: &Value) -> bool {
    !matches!(v, Value::Nil | Value::Boolean(false))
}

fn show(v: &Value) -> String {
    match v {
        Value::String(s) => format!("'{}'", s.to_string_lossy()),
        other => other.type_name().to_string(),
    }
}

// ---------------------------------------------------------------------------
// Parameter binding

fn utf8(b: &[u8]) -> bool {
    std::str::from_utf8(b).is_ok()
}

#[allow(clippy::unnecessary_cast)]
fn bind_value(api: &Api, stmt: Handle, idx: u64, v: &Value, label: &str) -> Result<()> {
    let st = unsafe {
        match v {
            Value::Nil => (api.duckdb_bind_null)(stmt, idx),
            Value::Boolean(b) => (api.duckdb_bind_boolean)(stmt, idx, *b),
            Value::Integer(i) => (api.duckdb_bind_int64)(stmt, idx, *i as i64),
            Value::Number(n) => (api.duckdb_bind_double)(stmt, idx, *n),
            Value::String(s) => {
                let b = s.as_bytes();
                if utf8(&b) {
                    (api.duckdb_bind_varchar_length)(
                        stmt,
                        idx,
                        b.as_ptr() as *const c_char,
                        b.len() as u64,
                    )
                } else {
                    (api.duckdb_bind_blob)(stmt, idx, b.as_ptr() as *const c_void, b.len() as u64)
                }
            }
            other => {
                return Err(err(format!(
                    "cannot bind {} as parameter {label}: use nil, boolean, number or string",
                    other.type_name()
                )))
            }
        }
    };
    if st != SUCCESS {
        return Err(err(format!("cannot bind parameter {label}")));
    }
    Ok(())
}

fn bind_params(api: &Api, stmt: Handle, params: &Value) -> Result<()> {
    let t = match params {
        Value::Nil => return Ok(()),
        Value::Table(t) => t,
        other => {
            return Err(err(format!(
                "parameters must be a table (array for ?, name-keyed for $name), got {}",
                other.type_name()
            )))
        }
    };
    unsafe { (api.duckdb_clear_bindings)(stmt) };
    // Positional length = the largest integer key, so holes bind as NULL ({1, nil, 3}).
    let mut n = 0usize;
    let mut named = false;
    for pair in t.pairs::<Value, Value>() {
        match pair?.0 {
            Value::Integer(i) if i > 0 => n = n.max(i as usize),
            Value::String(_) => named = true,
            _ => return Err(err("parameter keys must be positive integers or strings")),
        }
    }
    if n > 0 {
        if named {
            return Err(err("parameters mix positional and named entries"));
        }
        for i in 1..=n {
            bind_value(
                api,
                stmt,
                i as u64,
                &t.raw_get::<Value>(i)?,
                &format!("#{i}"),
            )?;
        }
        return Ok(());
    }
    for pair in t.pairs::<Value, Value>() {
        let (k, v) = pair?;
        let Value::String(name) = k else {
            return Err(err("named parameters must have string keys"));
        };
        let name = name.to_string_lossy();
        let bare = name.strip_prefix('$').unwrap_or(&name);
        let c = cstring(bare, "parameter name")?;
        let mut idx = 0u64;
        if unsafe { (api.duckdb_bind_parameter_index)(stmt, &mut idx, c.as_ptr()) } != SUCCESS {
            return Err(err(format!(
                "no parameter named '${bare}' in the statement"
            )));
        }
        bind_value(api, stmt, idx, &v, &format!("${bare}"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Running statements

fn prepare(conn: &Rc<Conn>, sql: &str) -> Result<Handle> {
    let api = conn.api;
    let csql = cstring(sql, "sql")?;
    let mut stmt = Handle::NULL;
    let st = unsafe { (api.duckdb_prepare)(conn.handle()?, csql.as_ptr(), &mut stmt) };
    if st != SUCCESS {
        let msg = unsafe { cstr((api.duckdb_prepare_error)(stmt)) };
        unsafe { (api.duckdb_destroy_prepare)(&mut stmt) };
        return Err(err(msg));
    }
    Ok(stmt)
}

fn execute(conn: &Rc<Conn>, stmt: Handle, params: &Value) -> Result<QResult> {
    let api = conn.api;
    bind_params(api, stmt, params)?;
    let mut res = DuckResult::zeroed();
    let st = unsafe { (api.duckdb_execute_prepared)(stmt, &mut res) };
    QResult::new(conn.clone(), res, st)
}

/// Run `sql`; with parameters it is prepared and bound, otherwise run directly
/// (which allows several statements separated by `;`).
fn run(conn: &Rc<Conn>, sql: &str, params: &Value) -> Result<QResult> {
    if matches!(params, Value::Nil) {
        let api = conn.api;
        let csql = cstring(sql, "sql")?;
        let mut res = DuckResult::zeroed();
        let st = unsafe { (api.duckdb_query)(conn.handle()?, csql.as_ptr(), &mut res) };
        return QResult::new(conn.clone(), res, st);
    }
    let mut stmt = prepare(conn, sql)?;
    let r = execute(conn, stmt, params);
    unsafe { (conn.api.duckdb_destroy_prepare)(&mut stmt) };
    r
}

// ---------------------------------------------------------------------------
// Results

pub struct QResult {
    conn: Rc<Conn>,
    res: RefCell<DuckResult>,
    names: Vec<String>,
    types: Vec<u32>,
    nrows: usize,
    changes: i64,
}

impl QResult {
    fn new(conn: Rc<Conn>, mut res: DuckResult, st: i32) -> Result<QResult> {
        let api = conn.api;
        if st != SUCCESS {
            let msg = unsafe { cstr((api.duckdb_result_error)(&mut res)) };
            unsafe { (api.duckdb_destroy_result)(&mut res) };
            return Err(err(msg));
        }
        let ncols = unsafe { (api.duckdb_column_count)(&mut res) };
        let mut names: Vec<String> = Vec::new();
        let mut types = Vec::new();
        for c in 0..ncols {
            let base = unsafe { cstr((api.duckdb_column_name)(&mut res, c)) };
            let mut name = base.clone();
            let mut k = 2;
            while names.contains(&name) {
                name = format!("{base}_{k}");
                k += 1;
            }
            names.push(name);
            types.push(unsafe { (api.duckdb_column_type)(&mut res, c) });
        }
        let changes = unsafe { (api.duckdb_rows_changed)(&mut res) } as i64;
        let mut q = QResult {
            conn,
            res: RefCell::new(res),
            names,
            types,
            nrows: 0,
            changes,
        };
        q.nrows = q.count_rows();
        Ok(q)
    }

    fn chunks<F: FnMut(Handle, usize) -> Result<()>>(&self, mut f: F) -> Result<()> {
        let api = self.conn.api;
        let res = self.res.borrow();
        let count = unsafe { (api.duckdb_result_chunk_count)(ptr::read(&*res)) };
        for i in 0..count {
            let mut chunk = unsafe { (api.duckdb_result_get_chunk)(ptr::read(&*res), i) };
            if chunk.is_null() {
                continue;
            }
            let size = unsafe { (api.duckdb_data_chunk_get_size)(chunk) } as usize;
            let r = f(chunk, size);
            unsafe { (api.duckdb_destroy_data_chunk)(&mut chunk) };
            r?;
        }
        Ok(())
    }

    fn count_rows(&self) -> usize {
        let mut total = 0;
        let _ = self.chunks(|_, n| {
            total += n;
            Ok(())
        });
        total
    }

    /// All values, column-major.
    fn columns(&self, lua: &Lua, raw: bool) -> Result<Vec<Vec<Value>>> {
        let dec = Decoder {
            api: self.conn.api,
            lua,
            raw,
        };
        let mut cols: Vec<Vec<Value>> = vec![Vec::with_capacity(self.nrows); self.names.len()];
        self.chunks(|chunk, n| {
            for (c, col) in cols.iter_mut().enumerate() {
                let v = unsafe { (self.conn.api.duckdb_data_chunk_get_vector)(chunk, c as u64) };
                col.extend(dec.vector(v, n)?);
            }
            Ok(())
        })?;
        Ok(cols)
    }

    fn row_table(&self, lua: &Lua, cols: &[Vec<Value>], i: usize) -> Result<Table> {
        let t = lua.create_table_with_capacity(0, self.names.len())?;
        for (c, name) in self.names.iter().enumerate() {
            let v = &cols[c][i];
            if !matches!(v, Value::Nil) {
                t.raw_set(name.as_str(), v.clone())?;
            }
        }
        Ok(t)
    }

    fn rows_iter(&self, lua: &Lua, o: Option<Table>) -> Result<mlua::Function> {
        let ro = read_opts(o.as_ref())?;
        let cols = self.columns(lua, ro.raw)?;
        let me = RowSource {
            names: self.names.clone(),
            cols,
            nrows: self.nrows,
        };
        let mut i = 0usize;
        lua.create_function_mut(move |lua, ()| {
            if i >= me.nrows {
                return Ok(Value::Nil);
            }
            let t = lua.create_table_with_capacity(0, me.names.len())?;
            for (c, name) in me.names.iter().enumerate() {
                if !matches!(me.cols[c][i], Value::Nil) {
                    t.raw_set(name.as_str(), me.cols[c][i].clone())?;
                }
            }
            i += 1;
            Ok(Value::Table(t))
        })
    }

    fn urows_iter(&self, lua: &Lua, o: Option<Table>) -> Result<mlua::Function> {
        let ro = read_opts(o.as_ref())?;
        let cols = self.columns(lua, ro.raw)?;
        let nrows = self.nrows;
        let mut i = 0usize;
        lua.create_function_mut(move |_, ()| {
            if i >= nrows {
                return Ok(MultiValue::from_vec(vec![Value::Nil]));
            }
            let row: Vec<Value> = cols.iter().map(|c| c[i].clone()).collect();
            i += 1;
            Ok(MultiValue::from_vec(row))
        })
    }

    pub fn data(&self, lua: &Lua, o: Option<Table>) -> Result<Table> {
        let ro = read_opts(o.as_ref())?;
        let cols = self.columns(lua, ro.raw)?;
        if ro.columnar {
            let out = lua.create_table()?;
            for (c, name) in self.names.iter().enumerate() {
                let t = lua.create_table_with_capacity(self.nrows, 0)?;
                for (i, v) in cols[c].iter().enumerate() {
                    if !matches!(v, Value::Nil) {
                        t.raw_set(i + 1, v.clone())?;
                    }
                }
                out.raw_set(name.as_str(), t)?;
            }
            out.raw_set("n", self.nrows)?;
            return Ok(out);
        }
        let rows = lua.create_table_with_capacity(self.nrows, 4)?;
        for i in 0..self.nrows {
            rows.raw_set(i + 1, self.row_table(lua, &cols, i)?)?;
        }
        if ro.plain {
            return Ok(rows);
        }
        let headers = lua.create_sequence_from(self.names.iter().map(|s| s.as_str()))?;
        let prelude: Table = lua.named_registry_value("luaduckdb.data")?;
        let build: mlua::Function = prelude.get("build")?;
        build.call((rows, headers))
    }
}

struct RowSource {
    names: Vec<String>,
    cols: Vec<Vec<Value>>,
    nrows: usize,
}

impl Drop for QResult {
    fn drop(&mut self) {
        unsafe { (self.conn.api.duckdb_destroy_result)(&mut *self.res.borrow_mut()) }
    }
}

impl UserData for QResult {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("columns", |lua, this| {
            lua.create_sequence_from(this.names.iter().map(|s| s.as_str()))
        });
        fields.add_field_method_get("types", |lua, this| {
            lua.create_sequence_from(this.types.iter().map(|t| type_name(*t)))
        });
        fields.add_field_method_get("nrows", |_, this| Ok(this.nrows));
        fields.add_field_method_get("ncols", |_, this| Ok(this.names.len()));
        fields.add_field_method_get("changes", |_, this| Ok(this.changes));
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_meta_method(MetaMethod::Len, |_, this, ()| Ok(this.nrows));
        methods.add_method("rows", |lua, this, o: Option<Table>| this.rows_iter(lua, o));
        methods.add_method("urows", |lua, this, o: Option<Table>| {
            this.urows_iter(lua, o)
        });
        methods.add_method("data", |lua, this, o: Option<Table>| this.data(lua, o));
    }
}

// ---------------------------------------------------------------------------
// Prepared statements

pub struct Stmt {
    conn: Rc<Conn>,
    stmt: Cell<Handle>,
    nparams: u64,
}

impl Stmt {
    fn handle(&self) -> Result<Handle> {
        self.conn.handle()?;
        if self.stmt.get().is_null() {
            return Err(err("statement is closed"));
        }
        Ok(self.stmt.get())
    }
    fn close(&self) {
        let mut s = self.stmt.replace(Handle::NULL);
        if !s.is_null() {
            unsafe { (self.conn.api.duckdb_destroy_prepare)(&mut s) };
        }
    }
}

impl Drop for Stmt {
    fn drop(&mut self) {
        self.close();
    }
}

impl UserData for Stmt {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("nparams", |_, this| Ok(this.nparams));
        fields.add_field_method_get("param_names", |lua, this| {
            let api = this.conn.api;
            let t = lua.create_table()?;
            let h = this.handle()?;
            for i in 1..=this.nparams {
                let p = unsafe { (api.duckdb_parameter_name)(h, i) };
                let name = unsafe { cstr(p) };
                if !p.is_null() {
                    unsafe { (api.duckdb_free)(p as *mut c_void) };
                }
                t.raw_set(i, name)?;
            }
            Ok(t)
        });
    }
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("query", |_, this, params: Option<Value>| {
            execute(&this.conn, this.handle()?, &params.unwrap_or(Value::Nil))
        });
        methods.add_method("run", |_, this, params: Option<Value>| {
            let r = execute(&this.conn, this.handle()?, &params.unwrap_or(Value::Nil))?;
            Ok(r.changes)
        });
        methods.add_method("close", |_, this, ()| {
            this.close();
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(format!("duckdb statement ({} parameters)", this.nparams))
        });
    }
}

// ---------------------------------------------------------------------------
// Appender

pub struct Appender {
    conn: Rc<Conn>,
    app: Cell<Handle>,
}

fn split_name(name: &str) -> (Option<&str>, &str) {
    match name.split_once('.') {
        Some((s, t)) if !s.is_empty() && !t.is_empty() => (Some(s), t),
        _ => (None, name),
    }
}

impl Appender {
    fn create(conn: &Rc<Conn>, table: &str, columns: Option<&[String]>) -> Result<Appender> {
        let api = conn.api;
        let (schema, tname) = split_name(table);
        let cschema = schema.map(|s| cstring(s, "schema")).transpose()?;
        let ctable = cstring(tname, "table name")?;
        let mut app = Handle::NULL;
        let st = unsafe {
            (api.duckdb_appender_create)(
                conn.handle()?,
                cschema.as_ref().map_or(ptr::null(), |c| c.as_ptr()),
                ctable.as_ptr(),
                &mut app,
            )
        };
        let a = Appender {
            conn: conn.clone(),
            app: Cell::new(app),
        };
        if st != SUCCESS {
            let msg = a.error_text();
            return Err(err(if msg.is_empty() {
                format!("cannot append to '{table}': no such table")
            } else {
                format!("cannot append to '{table}': {msg}")
            }));
        }
        if let Some(cols) = columns {
            for c in cols {
                let cc = cstring(c, "column name")?;
                if unsafe { (api.duckdb_appender_add_column)(app, cc.as_ptr()) } != SUCCESS {
                    return Err(err(format!(
                        "table '{table}' has no column named '{c}' ({})",
                        a.error_text()
                    )));
                }
            }
        }
        Ok(a)
    }

    fn error_text(&self) -> String {
        let h = self.app.get();
        if h.is_null() {
            return String::new();
        }
        unsafe { cstr((self.conn.api.duckdb_appender_error)(h)) }
    }

    fn handle(&self) -> Result<Handle> {
        self.conn.handle()?;
        if self.app.get().is_null() {
            return Err(err("appender is closed"));
        }
        Ok(self.app.get())
    }

    #[allow(clippy::unnecessary_cast)]
    fn append_value(&self, v: &Value, ctx: &str) -> Result<()> {
        let api = self.conn.api;
        let h = self.handle()?;
        let st = unsafe {
            match v {
                Value::Nil => (api.duckdb_append_null)(h),
                Value::Boolean(b) => (api.duckdb_append_bool)(h, *b),
                Value::Integer(i) => (api.duckdb_append_int64)(h, *i as i64),
                Value::Number(n) => (api.duckdb_append_double)(h, *n),
                Value::String(s) => {
                    let b = s.as_bytes();
                    if utf8(&b) {
                        (api.duckdb_append_varchar_length)(h, b.as_ptr() as *const c_char, b.len() as u64)
                    } else {
                        (api.duckdb_append_blob)(h, b.as_ptr() as *const c_void, b.len() as u64)
                    }
                }
                other => {
                    return Err(err(format!(
                        "unsupported value of type {}{ctx}: nested values are not supported, use nil, boolean, number or string",
                        other.type_name()
                    )))
                }
            }
        };
        if st != SUCCESS {
            return Err(err(format!(
                "cannot append value{ctx}: {}",
                self.error_text()
            )));
        }
        Ok(())
    }

    fn end_row(&self) -> Result<()> {
        let st = unsafe { (self.conn.api.duckdb_appender_end_row)(self.handle()?) };
        if st != SUCCESS {
            return Err(err(format!("cannot append row: {}", self.error_text())));
        }
        Ok(())
    }

    fn flush(&self) -> Result<()> {
        let st = unsafe { (self.conn.api.duckdb_appender_flush)(self.handle()?) };
        if st != SUCCESS {
            return Err(err(format!("cannot flush appender: {}", self.error_text())));
        }
        Ok(())
    }

    /// Flush and release. Errors from the final flush are reported.
    fn finish(&self) -> Result<()> {
        let h = self.app.get();
        if h.is_null() {
            return Ok(());
        }
        let api = self.conn.api;
        let st = unsafe { (api.duckdb_appender_close)(h) };
        let msg = if st != SUCCESS {
            self.error_text()
        } else {
            String::new()
        };
        let mut hh = self.app.replace(Handle::NULL);
        unsafe { (api.duckdb_appender_destroy)(&mut hh) };
        if st != SUCCESS {
            return Err(err(format!("cannot finish appending: {msg}")));
        }
        Ok(())
    }

    /// Release without reporting (used on error paths and drop).
    fn discard(&self) {
        let mut h = self.app.replace(Handle::NULL);
        if !h.is_null() {
            unsafe { (self.conn.api.duckdb_appender_destroy)(&mut h) };
        }
    }
}

impl Drop for Appender {
    fn drop(&mut self) {
        let _ = self.finish();
        self.discard();
    }
}

impl UserData for Appender {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        // app:append(v1, v2, ...) appends one complete row, in column order.
        methods.add_method("append", |_, this, args: MultiValue| {
            for (i, v) in args.iter().enumerate() {
                this.append_value(v, &format!(" (argument {})", i + 1))?;
            }
            this.end_row()
        });
        methods.add_method("flush", |_, this, ()| this.flush());
        methods.add_method("close", |_, this, ()| this.finish());
    }
}

// ---------------------------------------------------------------------------
// Bulk insert from Lua data

struct Source {
    rows: Vec<Table>,
    names: Vec<String>,
}

/// Accepts a plain array of records, a data object, or userdata with `:totable()` and `.headers`.
fn read_source(src: &Value, columns: Option<Vec<String>>) -> Result<Source> {
    use mlua::ObjectLike;
    let (rows, headers): (Table, Option<Table>) = match src {
        Value::Table(t) => (t.clone(), t.get::<Option<Table>>("headers")?),
        Value::UserData(u) => {
            let headers = u.get::<Option<Table>>("headers")?;
            if headers.is_none() && columns.is_none() {
                return Err(err(
                    "data has no headers: give it headers or pass opts.columns",
                ));
            }
            (u.call_method::<Table>("totable", ())?, headers)
        }
        other => {
            return Err(err(format!(
                "data must be an array of records or a data object, got {}",
                other.type_name()
            )))
        }
    };
    let n = rows.raw_len();
    let rows_t: Vec<Table> = (1..=n)
        .map(|i| match rows.raw_get::<Value>(i)? {
            Value::Table(t) => Ok(t),
            other => Err(err(format!(
                "row {i} must be a table, got {}",
                other.type_name()
            ))),
        })
        .collect::<Result<_>>()?;
    let names = match (columns, headers) {
        (Some(c), _) => c,
        (None, Some(h)) => h.sequence_values::<String>().collect::<Result<_>>()?,
        (None, None) => {
            let mut set = BTreeSet::new();
            for r in &rows_t {
                for pair in r.pairs::<Value, Value>() {
                    if let (Value::String(s), _) = pair? {
                        set.insert(s.to_string_lossy());
                    }
                }
            }
            set.into_iter().collect()
        }
    };
    if names.is_empty() {
        return Err(err(
            "no columns to insert (pass opts.columns for empty or array-style rows)",
        ));
    }
    Ok(Source {
        rows: rows_t,
        names,
    })
}

fn opt_columns(o: &Option<Table>) -> Result<Option<Vec<String>>> {
    match o {
        Some(o) => o
            .get::<Option<Table>>("columns")?
            .map(|c| c.sequence_values::<String>().collect::<Result<_>>())
            .transpose(),
        None => Ok(None),
    }
}

fn check_opts(o: &Option<Table>, valid: &[&str]) -> Result<()> {
    if let Some(o) = o {
        for pair in o.pairs::<String, Value>() {
            let (k, _) = pair?;
            if !valid.contains(&k.as_str()) {
                return Err(err(format!(
                    "unknown option '{k}' (valid: {})",
                    valid.join(", ")
                )));
            }
        }
    }
    Ok(())
}

fn insert_rows(conn: &Rc<Conn>, table: &str, src: &Source) -> Result<usize> {
    let app = Appender::create(conn, table, Some(&src.names))?;
    let r = (|| {
        for (i, row) in src.rows.iter().enumerate() {
            for name in &src.names {
                let v = row.get::<Value>(name.as_str())?;
                app.append_value(&v, &format!(" in column '{name}' of row {}", i + 1))?;
            }
            app.end_row()?;
        }
        app.finish()
    })();
    if let Err(e) = r {
        app.discard();
        return Err(e);
    }
    Ok(src.rows.len())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Bool,
    Int,
    Double,
    Str,
}

fn infer_kind(rows: &[Table], name: &str) -> Result<Option<Kind>> {
    let mut cur: Option<Kind> = None;
    for r in rows {
        let k = match r.get::<Value>(name)? {
            Value::Nil => continue,
            Value::Boolean(_) => Kind::Bool,
            Value::Integer(_) => Kind::Int,
            Value::Number(_) => Kind::Double,
            Value::String(s) => {
                if !utf8(&s.as_bytes()) {
                    return Err(err(format!(
                        "column '{name}' holds non-UTF-8 bytes; set opts.schema = {{ {name} = \"BLOB\" }}"
                    )));
                }
                Kind::Str
            }
            other => {
                return Err(err(format!(
                "unsupported value of type {} in column '{name}': nested values are not supported",
                other.type_name()
            )))
            }
        };
        cur = match (cur, k) {
            (None, k) => Some(k),
            (Some(a), b) if a == b => Some(a),
            (Some(Kind::Int), Kind::Double) | (Some(Kind::Double), Kind::Int) => Some(Kind::Double),
            _ => {
                return Err(err(format!(
                    "mixed value types in column '{name}'; set opts.schema = {{ {name} = \"<SQL type>\" }}"
                )))
            }
        };
    }
    Ok(cur)
}

fn register(conn: &Rc<Conn>, name: &str, data: &Value, o: Option<Table>) -> Result<usize> {
    check_opts(&o, &["columns", "schema"])?;
    let src = read_source(data, opt_columns(&o)?)?;
    let overrides = match &o {
        Some(o) => o.get::<Option<Table>>("schema")?,
        None => None,
    };
    if let Some(t) = &overrides {
        for pair in t.pairs::<String, String>() {
            let (k, _) = pair?;
            if !src.names.contains(&k) {
                return Err(err(format!("opts.schema names unknown column '{k}'")));
            }
        }
    }
    let mut defs = Vec::new();
    for n in &src.names {
        let ty = match overrides
            .as_ref()
            .map(|t| t.get::<Option<String>>(n.as_str()))
            .transpose()?
            .flatten()
        {
            Some(t) => t,
            None => match infer_kind(&src.rows, n)? {
                Some(Kind::Bool) => "BOOLEAN",
                Some(Kind::Int) => "BIGINT",
                Some(Kind::Double) => "DOUBLE",
                // An all-nil column has no evidence; store it as text.
                Some(Kind::Str) | None => "VARCHAR",
            }
            .to_string(),
        };
        defs.push(format!("{} {}", quote_ident(n), ty));
    }
    let (schema, tname) = split_name(name);
    let full = match schema {
        Some(s) => format!("{}.{}", quote_ident(s), quote_ident(tname)),
        None => quote_ident(tname),
    };
    run(
        conn,
        &format!("CREATE OR REPLACE TABLE {full} ({})", defs.join(", ")),
        &Value::Nil,
    )?;
    insert_rows(conn, name, &src)
}

// ---------------------------------------------------------------------------
// The database object

pub struct Db(pub Rc<Conn>);

impl UserData for Db {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("exec", |_, this, (sql, params): (String, Option<Value>)| {
            Ok(run(&this.0, &sql, &params.unwrap_or(Value::Nil))?.changes)
        });
        methods.add_method(
            "query",
            |_, this, (sql, params): (String, Option<Value>)| {
                run(&this.0, &sql, &params.unwrap_or(Value::Nil))
            },
        );
        methods.add_method(
            "data",
            |lua, this, (sql, params, o): (String, Option<Value>, Option<Table>)| {
                run(&this.0, &sql, &params.unwrap_or(Value::Nil))?.data(lua, o)
            },
        );
        methods.add_method(
            "rows",
            |lua, this, (sql, params, o): (String, Option<Value>, Option<Table>)| {
                run(&this.0, &sql, &params.unwrap_or(Value::Nil))?.rows_iter(lua, o)
            },
        );
        methods.add_method(
            "urows",
            |lua, this, (sql, params, o): (String, Option<Value>, Option<Table>)| {
                run(&this.0, &sql, &params.unwrap_or(Value::Nil))?.urows_iter(lua, o)
            },
        );
        methods.add_method("prepare", |_, this, sql: String| {
            let stmt = prepare(&this.0, &sql)?;
            let nparams = unsafe { (this.0.api.duckdb_nparams)(stmt) };
            Ok(Stmt {
                conn: this.0.clone(),
                stmt: Cell::new(stmt),
                nparams,
            })
        });
        methods.add_method(
            "appender",
            |_, this, (table, o): (String, Option<Table>)| {
                check_opts(&o, &["columns"])?;
                let cols = opt_columns(&o)?;
                Appender::create(&this.0, &table, cols.as_deref())
            },
        );
        methods.add_method(
            "insert",
            |_, this, (table, data, o): (String, Value, Option<Table>)| {
                check_opts(&o, &["columns"])?;
                let src = read_source(&data, opt_columns(&o)?)?;
                insert_rows(&this.0, &table, &src)
            },
        );
        methods.add_method(
            "register",
            |_, this, (name, data, o): (String, Value, Option<Table>)| {
                register(&this.0, &name, &data, o)
            },
        );
        methods.add_method("interrupt", |_, this, ()| {
            unsafe { (this.0.api.duckdb_interrupt)(this.0.handle()?) };
            Ok(())
        });
        methods.add_method("close", |_, this, ()| {
            this.0.close();
            Ok(())
        });
        methods.add_meta_method(MetaMethod::ToString, |_, this, ()| {
            Ok(if this.0.closed.get() {
                "duckdb database (closed)"
            } else {
                "duckdb database"
            })
        });
    }
}
