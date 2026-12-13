//! Minimal runtime binding to the libduckdb C API (v1.4 `duckdb.h`).
//!
//! The library is opened with `dlopen` / `LoadLibrary` the first time it is
//! needed, so this crate has no build-time dependency on DuckDB and no import
//! library is required on Windows.

#![allow(non_camel_case_types, clippy::missing_safety_doc)]

use std::ffi::{c_char, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// `duckdb_state`: 0 = success, 1 = error.
pub type State = i32;
pub const SUCCESS: State = 0;

/// Single-pointer handle structs (`duckdb_database`, `duckdb_connection`, ...).
#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct Handle(pub *mut c_void);

impl Handle {
    pub const NULL: Handle = Handle(std::ptr::null_mut());
    pub fn is_null(&self) -> bool {
        self.0.is_null()
    }
}

/// `duckdb_result` (six machine words; filled in by the library).
#[repr(C)]
pub struct DuckResult {
    _deprecated: [usize; 5],
    internal: *mut c_void,
}

impl DuckResult {
    pub fn zeroed() -> DuckResult {
        DuckResult {
            _deprecated: [0; 5],
            internal: std::ptr::null_mut(),
        }
    }
}

macro_rules! api {
    ($( fn $name:ident($($arg:ident: $t:ty),*) $(-> $ret:ty)?; )*) => {
        pub struct Api {
            $( pub $name: unsafe extern "C" fn($($t),*) $(-> $ret)?, )*
            _lib: libloading::Library,
        }
        impl Api {
            unsafe fn bind(lib: libloading::Library) -> Result<Api, String> {
                Ok(Api {
                    $( $name: *lib
                        .get::<unsafe extern "C" fn($($t),*) $(-> $ret)?>(
                            concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("missing symbol {}: {}", stringify!($name), e))?,
                    )*
                    _lib: lib,
                })
            }
        }
    };
}

api! {
    fn duckdb_library_version() -> *const c_char;
    fn duckdb_create_config(out: *mut Handle) -> State;
    fn duckdb_set_config(cfg: Handle, name: *const c_char, value: *const c_char) -> State;
    fn duckdb_destroy_config(cfg: *mut Handle);
    fn duckdb_open_ext(path: *const c_char, out: *mut Handle, cfg: Handle, err: *mut *mut c_char) -> State;
    fn duckdb_close(db: *mut Handle);
    fn duckdb_connect(db: Handle, out: *mut Handle) -> State;
    fn duckdb_disconnect(con: *mut Handle);
    fn duckdb_interrupt(con: Handle);
    fn duckdb_free(ptr: *mut c_void);

    fn duckdb_query(con: Handle, sql: *const c_char, out: *mut DuckResult) -> State;
    fn duckdb_destroy_result(res: *mut DuckResult);
    fn duckdb_column_count(res: *mut DuckResult) -> u64;
    fn duckdb_column_name(res: *mut DuckResult, col: u64) -> *const c_char;
    fn duckdb_column_type(res: *mut DuckResult, col: u64) -> u32;
    fn duckdb_result_error(res: *mut DuckResult) -> *const c_char;
    fn duckdb_rows_changed(res: *mut DuckResult) -> u64;
    fn duckdb_result_chunk_count(res: DuckResult) -> u64;
    fn duckdb_result_get_chunk(res: DuckResult, idx: u64) -> Handle;

    fn duckdb_prepare(con: Handle, sql: *const c_char, out: *mut Handle) -> State;
    fn duckdb_prepare_error(stmt: Handle) -> *const c_char;
    fn duckdb_destroy_prepare(stmt: *mut Handle);
    fn duckdb_nparams(stmt: Handle) -> u64;
    fn duckdb_parameter_name(stmt: Handle, idx: u64) -> *mut c_char;
    fn duckdb_bind_parameter_index(stmt: Handle, out: *mut u64, name: *const c_char) -> State;
    fn duckdb_bind_boolean(stmt: Handle, idx: u64, v: bool) -> State;
    fn duckdb_bind_int64(stmt: Handle, idx: u64, v: i64) -> State;
    fn duckdb_bind_double(stmt: Handle, idx: u64, v: f64) -> State;
    fn duckdb_bind_varchar_length(stmt: Handle, idx: u64, v: *const c_char, len: u64) -> State;
    fn duckdb_bind_blob(stmt: Handle, idx: u64, v: *const c_void, len: u64) -> State;
    fn duckdb_bind_null(stmt: Handle, idx: u64) -> State;
    fn duckdb_clear_bindings(stmt: Handle) -> State;
    fn duckdb_execute_prepared(stmt: Handle, out: *mut DuckResult) -> State;

    fn duckdb_appender_create(con: Handle, schema: *const c_char, table: *const c_char, out: *mut Handle) -> State;
    fn duckdb_appender_add_column(app: Handle, name: *const c_char) -> State;
    fn duckdb_appender_error(app: Handle) -> *const c_char;
    fn duckdb_appender_flush(app: Handle) -> State;
    fn duckdb_appender_close(app: Handle) -> State;
    fn duckdb_appender_destroy(app: *mut Handle) -> State;
    fn duckdb_appender_end_row(app: Handle) -> State;
    fn duckdb_append_null(app: Handle) -> State;
    fn duckdb_append_bool(app: Handle, v: bool) -> State;
    fn duckdb_append_int64(app: Handle, v: i64) -> State;
    fn duckdb_append_double(app: Handle, v: f64) -> State;
    fn duckdb_append_varchar_length(app: Handle, v: *const c_char, len: u64) -> State;
    fn duckdb_append_blob(app: Handle, v: *const c_void, len: u64) -> State;

    fn duckdb_data_chunk_get_size(chunk: Handle) -> u64;
    fn duckdb_data_chunk_get_vector(chunk: Handle, col: u64) -> Handle;
    fn duckdb_destroy_data_chunk(chunk: *mut Handle);
    fn duckdb_vector_get_column_type(v: Handle) -> Handle;
    fn duckdb_vector_get_data(v: Handle) -> *mut c_void;
    fn duckdb_vector_get_validity(v: Handle) -> *mut u64;
    fn duckdb_list_vector_get_size(v: Handle) -> u64;
    fn duckdb_list_vector_get_child(v: Handle) -> Handle;
    fn duckdb_struct_vector_get_child(v: Handle, idx: u64) -> Handle;
    fn duckdb_array_vector_get_child(v: Handle) -> Handle;

    fn duckdb_get_type_id(t: Handle) -> u32;
    fn duckdb_destroy_logical_type(t: *mut Handle);
    fn duckdb_decimal_scale(t: Handle) -> u8;
    fn duckdb_decimal_internal_type(t: Handle) -> u32;
    fn duckdb_enum_internal_type(t: Handle) -> u32;
    fn duckdb_enum_dictionary_size(t: Handle) -> u32;
    fn duckdb_enum_dictionary_value(t: Handle, idx: u64) -> *mut c_char;
    fn duckdb_struct_type_child_count(t: Handle) -> u64;
    fn duckdb_struct_type_child_name(t: Handle, idx: u64) -> *mut c_char;
    fn duckdb_array_type_array_size(t: Handle) -> u64;
}

/// The libduckdb version this module was developed and tested against.
pub const TESTED_VERSION: &str = "v1.4";

static API: OnceLock<Api> = OnceLock::new();
static EXPLICIT_PATH: OnceLock<PathBuf> = OnceLock::new();

#[cfg(windows)]
const LIB_NAMES: &[&str] = &["duckdb.dll"];
#[cfg(target_os = "macos")]
const LIB_NAMES: &[&str] = &["libduckdb.dylib"];
#[cfg(all(not(windows), not(target_os = "macos")))]
const LIB_NAMES: &[&str] = &["libduckdb.so"];

/// Record an explicit library path (`duckdb.library(path)`); only valid before loading.
pub fn set_library_path(p: &str) -> Result<(), String> {
    if API.get().is_some() {
        return Err("libduckdb is already loaded".into());
    }
    EXPLICIT_PATH
        .set(PathBuf::from(p))
        .map_err(|_| "the library path was already set".to_string())
}

/// Directories to search: next to this module (found through `package.cpath`), then the loader default.
fn candidates(extra_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(p) = EXPLICIT_PATH.get() {
        out.push(p.clone());
    }
    if let Ok(p) = std::env::var("LUA_DUCKDB_LIB") {
        if !p.is_empty() {
            out.push(PathBuf::from(p));
        }
    }
    for d in extra_dirs {
        for n in LIB_NAMES {
            out.push(d.join(n));
        }
    }
    for n in LIB_NAMES {
        out.push(PathBuf::from(n));
    }
    out
}

/// Load libduckdb on first use. `extra_dirs` are directories taken from `package.cpath`.
pub fn api(extra_dirs: &[PathBuf]) -> Result<&'static Api, String> {
    if let Some(a) = API.get() {
        return Ok(a);
    }
    let mut tried = Vec::new();
    for c in candidates(extra_dirs) {
        let is_path = c.components().count() > 1;
        if is_path && !Path::new(&c).exists() {
            tried.push(format!("{} (not found)", c.display()));
            continue;
        }
        match unsafe { libloading::Library::new(&c) } {
            Ok(lib) => match unsafe { Api::bind(lib) } {
                Ok(a) => {
                    let _ = API.set(a);
                    return Ok(API.get().expect("just set"));
                }
                Err(e) => tried.push(format!("{}: {}", c.display(), e)),
            },
            Err(e) => tried.push(format!("{}: {}", c.display(), e)),
        }
    }
    Err(format!(
        "cannot load the DuckDB library (libduckdb {}.x); set LUA_DUCKDB_LIB, call duckdb.library(path), or put it next to the module. Tried: {}",
        TESTED_VERSION,
        tried.join("; ")
    ))
}
