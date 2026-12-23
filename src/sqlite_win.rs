use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::OnceLock;
use windows::core::PCSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

pub const SQLITE_OK: c_int = 0;
pub const SQLITE_ROW: c_int = 100;
pub const SQLITE_NULL: c_int = 5;
pub const SQLITE_OPEN_READWRITE: c_int = 0x0000_0002;

type FnOpenV2 =
    unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type FnCloseV2 = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnBusyTimeout = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnPrepareV2 = unsafe extern "C" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type FnBindInt64 = unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int;
type FnStep = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnFinalize = unsafe extern "C" fn(*mut c_void) -> c_int;
type FnColumnInt64 = unsafe extern "C" fn(*mut c_void, c_int) -> i64;
type FnColumnType = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type FnColumnText = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type FnColumnBlob = unsafe extern "C" fn(*mut c_void, c_int) -> *const u8;
type FnColumnBytes = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

struct Api {
    _module: HMODULE,
    open_v2: FnOpenV2,
    close_v2: FnCloseV2,
    busy_timeout: FnBusyTimeout,
    prepare_v2: FnPrepareV2,
    bind_int64: FnBindInt64,
    step: FnStep,
    finalize: FnFinalize,
    column_int64: FnColumnInt64,
    column_type: FnColumnType,
    column_text: FnColumnText,
    column_blob: FnColumnBlob,
    column_bytes: FnColumnBytes,
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(|| unsafe {
        let h = LoadLibraryA(PCSTR(b"winsqlite3.dll\0".as_ptr())).ok()?;
        macro_rules! sym {
            ($name:literal, $ty:ty) => {{
                let p = GetProcAddress(h, PCSTR($name.as_ptr()))?;
                std::mem::transmute::<_, $ty>(p)
            }};
        }
        Some(Api {
            _module: h,
            open_v2: sym!(b"sqlite3_open_v2\0", FnOpenV2),
            close_v2: sym!(b"sqlite3_close_v2\0", FnCloseV2),
            busy_timeout: sym!(b"sqlite3_busy_timeout\0", FnBusyTimeout),
            prepare_v2: sym!(b"sqlite3_prepare_v2\0", FnPrepareV2),
            bind_int64: sym!(b"sqlite3_bind_int64\0", FnBindInt64),
            step: sym!(b"sqlite3_step\0", FnStep),
            finalize: sym!(b"sqlite3_finalize\0", FnFinalize),
            column_int64: sym!(b"sqlite3_column_int64\0", FnColumnInt64),
            column_type: sym!(b"sqlite3_column_type\0", FnColumnType),
            column_text: sym!(b"sqlite3_column_text\0", FnColumnText),
            column_blob: sym!(b"sqlite3_column_blob\0", FnColumnBlob),
            column_bytes: sym!(b"sqlite3_column_bytes\0", FnColumnBytes),
        })
    })
    .as_ref()
}

pub struct SqliteConn {
    db: *mut c_void,
    api: &'static Api,
}

impl SqliteConn {
    pub fn open_readwrite(path: &str) -> Option<Self> {
        let a = api()?;
        let cpath = CString::new(path).ok()?;
        let mut db: *mut c_void = std::ptr::null_mut();
        let rc = unsafe { (a.open_v2)(cpath.as_ptr(), &mut db, SQLITE_OPEN_READWRITE, std::ptr::null()) };
        if rc != SQLITE_OK || db.is_null() {
            if !db.is_null() {
                unsafe { (a.close_v2)(db) };
            }
            return None;
        }
        unsafe { (a.busy_timeout)(db, 1000) };
        Some(Self { db, api: a })
    }

    pub fn prepare(&self, sql: &str) -> Option<SqliteStmt<'_>> {
        let csql = CString::new(sql).ok()?;
        let mut stmt: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            (self.api.prepare_v2)(self.db, csql.as_ptr(), -1, &mut stmt, std::ptr::null_mut())
        };
        if rc != SQLITE_OK || stmt.is_null() {
            return None;
        }
        Some(SqliteStmt {
            stmt,
            api: self.api,
            _marker: std::marker::PhantomData,
        })
    }
}

impl Drop for SqliteConn {
    fn drop(&mut self) {
        if !self.db.is_null() {
            unsafe { (self.api.close_v2)(self.db) };
            self.db = std::ptr::null_mut();
        }
    }
}

pub struct SqliteStmt<'a> {
    stmt: *mut c_void,
    api: &'static Api,
    _marker: std::marker::PhantomData<&'a SqliteConn>,
}

impl<'a> SqliteStmt<'a> {
    pub fn bind_i64(&self, idx: i32, val: i64) {
        unsafe { (self.api.bind_int64)(self.stmt, idx, val) };
    }

    pub fn step_row(&self) -> bool {
        unsafe { (self.api.step)(self.stmt) == SQLITE_ROW }
    }

    pub fn col_i64(&self, col: i32) -> i64 {
        unsafe { (self.api.column_int64)(self.stmt, col) }
    }

    pub fn col_text(&self, col: i32) -> Option<String> {
        unsafe {
            if (self.api.column_type)(self.stmt, col) == SQLITE_NULL {
                return None;
            }
            let ptr = (self.api.column_text)(self.stmt, col);
            let len = (self.api.column_bytes)(self.stmt, col);
            if ptr.is_null() || len <= 0 {
                return Some(String::new());
            }
            let slice = std::slice::from_raw_parts(ptr, len as usize);
            Some(String::from_utf8_lossy(slice).into_owned())
        }
    }

    pub fn col_blob_utf8(&self, col: i32) -> Option<String> {
        unsafe {
            if (self.api.column_type)(self.stmt, col) == SQLITE_NULL {
                return None;
            }
            let ptr = (self.api.column_blob)(self.stmt, col);
            let len = (self.api.column_bytes)(self.stmt, col);
            if ptr.is_null() || len <= 0 {
                return Some(String::new());
            }
            let mut slice = std::slice::from_raw_parts(ptr, len as usize);
            if slice.len() >= 3 && slice[0] == 0xEF && slice[1] == 0xBB && slice[2] == 0xBF {
                slice = &slice[3..];
            }
            Some(String::from_utf8_lossy(slice).into_owned())
        }
    }
}

impl<'a> Drop for SqliteStmt<'a> {
    fn drop(&mut self) {
        if !self.stmt.is_null() {
            unsafe { (self.api.finalize)(self.stmt) };
            self.stmt = std::ptr::null_mut();
        }
    }
}
