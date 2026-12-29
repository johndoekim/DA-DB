//! DuckDB C API(v1)에서 쓰는 함수와 구조체의 선언. 공식 `duckdb.h`(v2.0.1)를 그대로 옮겼다.
//!
//! 쓰는 것만 적는다. 부르는 일은 [`crate::engine`]이 맡고, 다른 모듈은 이 함수를 직접 부르지 않는다.

use std::ffi::{c_char, c_int, c_void};

use libloading::Library;

/// 엔진이 준 불투명한 포인터(DB, 연결, 준비한 문장, 묶음, 열 벡터, 타입).
pub(crate) type Handle = *mut c_void;

/// `duckdb_state`. 0이 성공이다.
pub(crate) type State = c_int;

/// 성공.
pub(crate) const SUCCESS: State = 0;

/// `duckdb_result`. 앞의 다섯은 없어질 칸이라 읽지 않는다. 크기를 맞추려고 둔다.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RawResult {
    column_count: u64,
    row_count: u64,
    rows_changed: u64,
    columns: *mut c_void,
    error_message: *mut c_char,
    internal_data: *mut c_void,
}

impl RawResult {
    pub(crate) const EMPTY: Self = Self {
        column_count: 0,
        row_count: 0,
        rows_changed: 0,
        columns: std::ptr::null_mut(),
        error_message: std::ptr::null_mut(),
        internal_data: std::ptr::null_mut(),
    };
}

/// `duckdb_string_t`. 12바이트까지는 구조체 안에 들어 있고, 더 길면 포인터다.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RawString {
    pub(crate) length: u32,
    /// 짧은 글이면 12바이트 전체가 글이다. 길면 앞 4바이트는 글의 처음이고 뒤 8바이트가 포인터다.
    pub(crate) rest: [u8; 12],
}

/// `duckdb_list_entry`. 목록 하나가 자식 벡터에서 차지하는 자리.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ListEntry {
    pub(crate) offset: u64,
    pub(crate) length: u64,
}

/// `duckdb_interval`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct RawInterval {
    pub(crate) months: i32,
    pub(crate) days: i32,
    pub(crate) micros: i64,
}

/// 함수마다 이름(`duckdb_` 뒤)과 모양을 적으면 라이브러리에서 찾아 담는다.
macro_rules! functions {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        /// 라이브러리에서 찾은 함수들.
        pub(crate) struct Api {
            $(pub(crate) $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            /// 함수들이 사는 라이브러리. 내리면 위의 포인터가 모두 무효가 된다.
            _library: Library,
        }

        impl Api {
            /// `library`에서 함수를 모두 찾는다.
            ///
            /// # Safety
            ///
            /// `library`가 공식 DuckDB 라이브러리여야 한다. 이름이 같고 모양이 다른 함수를 부르면 정의되지 않은 동작이다.
            pub(crate) unsafe fn new(library: Library) -> Result<Self, libloading::Error> {
                $(
                    // SAFETY: 모양은 공식 헤더에서 옮겼고, 부르는 쪽이 공식 라이브러리임을 보장한다.
                    let $name = *unsafe {
                        library.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(
                            concat!("duckdb_", stringify!($name), "\0").as_bytes(),
                        )
                    }?;
                )*
                Ok(Self { $($name,)* _library: library })
            }
        }
    };
}

functions! {
    library_version() -> *const c_char;
    free(*mut c_void);

    create_config(*mut Handle) -> State;
    set_config(Handle, *const c_char, *const c_char) -> State;
    destroy_config(*mut Handle);

    create_instance_cache() -> Handle;
    get_or_create_from_cache(Handle, *const c_char, *mut Handle, Handle, *mut *mut c_char) -> State;
    close(*mut Handle);
    connect(Handle, *mut Handle) -> State;
    disconnect(*mut Handle);
    interrupt(Handle);

    prepare(Handle, *const c_char, *mut Handle) -> State;
    prepare_error(Handle) -> *const c_char;
    nparams(Handle) -> u64;
    destroy_prepare(*mut Handle);
    prepared_statement_type(Handle) -> c_int;
    bind_varchar(Handle, u64, *const c_char) -> State;

    pending_prepared_streaming(Handle, *mut Handle) -> State;
    pending_error(Handle) -> *const c_char;
    execute_pending(Handle, *mut RawResult) -> State;
    destroy_pending(*mut Handle);

    result_error(*mut RawResult) -> *const c_char;
    result_return_type(RawResult) -> c_int;
    result_is_streaming(RawResult) -> bool;
    destroy_result(*mut RawResult);
    column_count(*mut RawResult) -> u64;
    column_name(*mut RawResult, u64) -> *const c_char;
    column_logical_type(*mut RawResult, u64) -> Handle;
    fetch_chunk(RawResult) -> Handle;

    data_chunk_get_size(Handle) -> u64;
    data_chunk_get_vector(Handle, u64) -> Handle;
    destroy_data_chunk(*mut Handle);
    vector_get_data(Handle) -> *mut c_void;
    vector_get_validity(Handle) -> *mut u64;
    list_vector_get_child(Handle) -> Handle;
    array_vector_get_child(Handle) -> Handle;
    struct_vector_get_child(Handle, u64) -> Handle;

    get_type_id(Handle) -> c_int;
    logical_type_get_alias(Handle) -> *mut c_char;
    decimal_width(Handle) -> u8;
    decimal_scale(Handle) -> u8;
    decimal_internal_type(Handle) -> c_int;
    enum_internal_type(Handle) -> c_int;
    enum_dictionary_size(Handle) -> u32;
    enum_dictionary_value(Handle, u64) -> *mut c_char;
    list_type_child_type(Handle) -> Handle;
    array_type_child_type(Handle) -> Handle;
    array_type_array_size(Handle) -> u64;
    map_type_key_type(Handle) -> Handle;
    map_type_value_type(Handle) -> Handle;
    struct_type_child_count(Handle) -> u64;
    struct_type_child_name(Handle, u64) -> *mut c_char;
    struct_type_child_type(Handle, u64) -> Handle;
    union_type_member_count(Handle) -> u64;
    union_type_member_name(Handle, u64) -> *mut c_char;
    union_type_member_type(Handle, u64) -> Handle;
    destroy_logical_type(*mut Handle);
}
