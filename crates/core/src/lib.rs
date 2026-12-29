//! DA-DB의 도메인 타입과 Driver trait.
//!
//! 화면(`dadb-app`)과 DB별 드라이버(`dadb-driver-*`)는 이 크레이트의 타입으로만 주고받는다.

#![warn(missing_docs)]

mod activity;
mod backup;
mod catalog;
mod comment;
mod compare;
mod complete;
mod connection;
mod copy_out;
mod database;
pub mod diagram;
mod driver;
mod edit;
mod error;
mod export;
mod filter;
mod find_name;
mod find_value;
mod format;
mod ident;
mod import;
mod lang;
mod links;
mod maintenance;
mod make_sql;
mod message;
mod outline;
mod parameters;
mod paste;
mod plan;
mod proxy;
mod result;
mod schema_map;
mod server_status;
mod snippet;
mod sql_check;
mod stats;
mod table_design;
mod transaction;
mod tunnel;
mod value;

pub use activity::{
    Activity, HiddenSessions, LockView, LockWait, ServerSession, SessionFilter, SessionKey,
    SessionState, SessionStop, SessionTools, StopOutcome,
};
pub use backup::{
    BACKUP_FILE, BackupCaution, BackupContent, BackupFormat, BackupOption, BackupScope,
    BackupTools, BackupUnit, ProductVersion, ToolCommand, ToolEndpoint, ToolFit, ToolInput,
    ToolJob, ToolOutcome, ToolRefusal, ToolTask, ToolText, best_tool, leading_version,
    looks_like_text, tool_fit,
};
pub use catalog::{
    ColumnDetail, ColumnFill, ColumnKey, ColumnMeta, ColumnSource, ConstraintKind, Ddl, DdlGap,
    DdlTarget, ForeignTarget, GroupLevel, GroupParent, IdentityKind, IndexKey, NameScope,
    Nullability, ObjectDetail, ObjectGroup, ObjectInfo, ObjectScope, RelationDetails, RelationInfo,
    RelationKind, RelationSizes, RoutineKind, SchemaInfo, TriggerEvent, TriggerTiming,
    sort_objects,
};
pub use comment::{CommentEdit, toggle_line_comments};
pub use compare::{
    Aspect, Change, DiffCounts, DiffPlace, PartNames, Presence, RelationDiff, SchemaDiff, compare,
    compare_one, compare_relations,
};
pub use complete::{
    BuiltinFunction, CandidateGroup, Completeness, CompletionSite, CursorStatement, DerivedColumn,
    DerivedColumns, DerivedKind, ExpectedObject, FunctionKind, KeywordCase, KeywordCaseMode,
    MatchRank, NameSite, NameTarget, ObjectName, Place, RelationPlace, RelationRef, RelationRole,
    RelationSource, StarSources, StatementIndex, TypeSlot, builtin_functions, builtin_name,
    builtin_types, completion_keywords, completion_site, is_exact_match, is_function_keyword,
    match_rank, name_at, rank_candidates, same_name, suggest_alias, type_may_be_omitted,
};
pub use connection::{
    AccessMode, ClientCert, ConnectionConfig, ConnectionPurpose, FileTarget, LoginMethod,
    NetworkTarget, Password, Route, Target, TargetKind, TlsMode, split_instance,
};
pub use copy_out::{CopyFormat, CopyLayout, CopyOptions, decode_copy_line};
pub use database::{DatabaseInfo, DatabaseWatch, OtherDatabases};
pub use driver::{
    CancelHandle, ChunkLimit, ClientCertSupport, CommandOutcome, Connection, Driver, Execution,
    HostForm, NetworkDefaults, ResultStream, TargetForm, Transport,
};
pub use edit::{
    EditRelation, EditSqlError, EditTarget, EditValueError, InsertSql, NotEditable, Reread,
    RowChange, Sameness, edit_kind, edit_relation, edit_target, edit_text, edit_value, row_keys,
    sameness, shows_type_only,
};
pub use error::{
    AuthFailure, BoxError, CancelError, ClientCertRefusal, ClientKeyProblem, ConnectError,
    CreateFileError, QueryError, ServerClosed, ServerError, TlsFailure,
};
pub use export::{
    CSV_BOM, CsvEncoding, CsvSeparator, ExportFormat, TextTable, XLSX_CONTENT_TYPES,
    XLSX_MAX_CELL_CHARS, XLSX_MAX_COLUMNS, XLSX_MAX_ROWS, XLSX_ROOT_RELS, XLSX_SHEET_END,
    XLSX_SHEET_START, XLSX_STYLES, XlsxCell, insert_prefix, json_keys, write_field,
    write_json_string, write_json_value, write_markdown_cell, write_markdown_text, write_name,
    write_sql_literal, write_xlsx_cell, write_xlsx_header, xlsx_column_name, xlsx_workbook,
    xlsx_workbook_rels,
};
pub use filter::{FilterError, FilterOp, FilterScratch, RowFilter, filter_order, row_matches};
pub use find_name::{FoundKind, FoundName, NameQuery, rank_names};
pub use find_value::{FoundRows, VALUE_ROWS, ValueSearch, columns_probe_sql};
pub use format::{FormatEdit, FormatGap, FormatOutcome, format_sql};
pub use ident::{
    PREVIEW_ROWS, preview_select, qualified_name, quote_identifier, scoped_name, table_select,
};
pub use import::{
    CopyBlock, CopyColumns, CopyField, CopyFit, CopyValueError, CsvError, CsvField, CsvReader,
    CsvRecord, EmptyFields, FileEncoding, FirstLine, IdentityValues, ImportBatch, ImportColumn,
    ImportPlan, ImportTarget, ImportWriter, OutOfRange, Quoting, RowError, RowProblem,
    TargetColumn, TargetNull, TargetValue, TextInBinary, UndoSupport, ValueLimit, copy_select,
    copy_value, csv_sample, guess_header, guess_separator, kind_fit, match_fields, match_names,
};
#[cfg(any(test, feature = "test-support"))]
pub use lang::with_language;
pub use lang::{Language, Text, language, plural, set_language};
pub use links::{
    Link, LinkColumn, LinkDirection, LinkGap, LinkedRelation, ReferencingKey, linked_relation,
    relation_links,
};
pub use maintenance::{
    MaintenanceEffect, MaintenanceOption, MaintenanceSql, MaintenanceTarget, MaintenanceTool,
    RelationTarget,
};
pub use make_sql::{InList, StatementKind, in_list, statement_template};
pub use message::{
    MAX_MESSAGE_BYTES, MAX_MESSAGES, MAX_ONE_MESSAGE_BYTES, MessageLog, MessageTail, ServerMessage,
};
pub use outline::{
    OutlinedColumn, OutlinedPart, OutlinedRelation, PartKind, SchemaOutline, foreign_key_text,
    key_text, without_home,
};
pub use parameters::{
    BindError, BoundSql, Parameter, ParameterError, ParameterKind, ParameterScope, ParameterValue,
    Parameters, find_parameters,
};
pub use paste::{PasteError, PastedTable, read_pasted_table};
pub use plan::{PlanDetail, PlanGap, PlanMode, PlanNode, QueryPlan, ShareOf, plan_gap};
pub use proxy::{ProxyConfig, ProxyFailure, ProxyField, ProxyLogin, ProxyRefusal};
pub use result::{
    ColumnInfo, ColumnKind, ColumnOrigin, DescribedStatement, OriginName, ResultChunk, ResultError,
    ResultRows, SortDirection,
};
pub use schema_map::{LinkRow, MappedTable, SchemaMap, TableLink, links_of};
pub use server_status::{
    StatusGraph, StatusLine, StatusSample, StatusSource, StatusUnit, status_values,
};
pub use snippet::{
    ExpandedSnippet, Snippet, SnippetNameProblem, builtin_snippets, expand_snippet,
    snippet_name_problem,
};
pub use sql_check::{
    ClientCopy, ColumnClauses, CountScope, MASKED_VALUE, Risk, RiskKind, ServerMatching, ServerSql,
    ServerView, ServerViewGap, SqlDialect, StatementInsertion, TableClauses, begins_implicitly,
    can_query_on_server, changes_session, client_copy, copy_layout, copy_source_query,
    create_index_condition, create_index_terms, create_table_by_line, create_table_clauses,
    create_table_columns, create_trigger_shape, created_body, find_risks, insert_after_statement,
    is_commit, is_read_only_sql, is_undoable_read, lifts_read_only, mask_secrets, module_body,
    rename_module, server_count_sql, server_view_sql, source_relation, split_statements,
    statements_to_run,
};
pub use stats::{CellStats, NumberStats, StatsBuilder};
pub use table_design::{
    ColumnDraft, ColumnId, ColumnShape, DefaultConstraint, DefaultShape, DesignFeature,
    DraftProblem, DropTarget, EditScope, ForeignDraft, ForeignPair, FragmentPlace, FragmentProblem,
    IndexKind, KeptAttributes, KeyDraft, KeySpec, MoveStep, NamedBy, Numbering, ReferentialAction,
    ShapeValue, TableChange, TableDesign, TableDraft, TableShape, alter_table_sql, can_drop,
    common_types, create_table_sql, drop_sql, rename_relation_sql, shown_columns, supports,
};
pub use transaction::{
    CommitMode, EditSavepoint, EditTransaction, StatementGuard, StrictMode, TransactionStatus,
    TransactionWatch,
};
pub use tunnel::{
    AgentProblem, HostKey, KeyFileProblem, SshAuth, SshConfig, SshFailure, SshServer, Tunnel,
    TunnelConfig, TunnelStream,
};
pub use value::{
    Array, ArrayDim, Date, DateStyle, DigitGrouping, DisplayFormat, FixedOffset, Inet, InetKind,
    Interval, Range, RangeBound, ShownValue, Time, TimeTz, Timestamp, TimestampTz, UtcOffsetSource,
    VIEW_LIMITS, Value, ValueSize, ValueView, ViewFormat, ViewLimits, compare_values,
    cut_long_line, display_float, display_label, hex_dump, pretty_json, pretty_xml,
};
