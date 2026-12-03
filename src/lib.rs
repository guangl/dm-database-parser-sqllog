//! # DM Database Parser - SQL Log
//!
//! 一个高性能的达梦数据库 SQL 日志解析器，支持流式处理。
//!
//! ## 功能特性
//!
//! - **高性能解析**: 使用缓冲读取逐条解析日志
//! - **简洁的 API**: 所有字段在解析时一次性填充，直接访问
//! - **完整的类型安全**: 使用强类型结构表示日志数据
//! - **详细的错误信息**: 提供清晰的错误类型和消息
//!
//! ## 快速开始
//!
//! 以下示例展示了最常见的三种使用场景。所有示例假设日志文件为 `sqllog.txt`。
//!
//! ### 示例 1：基础迭代
//!
//! 使用 `records` 打开文件，逐条读取 SQL 记录。
//!
//! ```rust,no_run
//! use dm_database_parser_sqllog::records;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! for result in records("sqllog.txt")? {
//!     let record = result?;
//!     println!("时间戳: {}", record.ts);
//!     println!("SQL: {}", record.sql);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ### 示例 2：过滤慢查询
//!
//! `filter_by_exec_time(100.0)` 保留耗时至少 100 毫秒的记录。开启 `EXECTIME_PREC_FLAG`
//! 后，日志中的 `EXECTIME: 100000(us)` 也会命中该阈值。
//!
//! ```rust,no_run
//! use dm_database_parser_sqllog::records;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! for record in records("sqllog.txt")?.filter_by_exec_time(100.0) {
//!     let sqllog = record?;
//!     println!("{}ms - {}", sqllog.exectime, sqllog.sql);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ### 示例 3：读取日志中的耗时和单位
//!
//! [`Sqllog::source_exectime`] 保存日志中的原始单位。
//!
//! ```rust,no_run
//! use dm_database_parser_sqllog::records;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! for result in records("sqllog.txt")? {
//!     let sqllog = result?;
//!     if let Some(time) = sqllog.source_exectime {
//!         let (value, unit) = time.into_parts();
//!         println!("{} | {value} {unit} | {}", sqllog.ts, sqllog.sql);
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! ## 日志格式
//!
//! 支持的日志格式示例：
//!
//! ```text
//! 2025-08-12 10:57:09.548 (EP[0] sess:123 thrd:456 user:alice trxid:789 stmt:999 appname:myapp) SELECT * FROM table
//! ```
//!
//! 可选的性能指标：
//!
//! ```text
//! SELECT * FROM table EXECTIME: 10.5(ms) ROWCOUNT: 100(rows) EXEC_ID: 12345.
//! ```

pub(crate) mod error;
pub(crate) mod filter;
pub(crate) mod parser;
pub(crate) mod record;

pub use error::{IoOperation, ParseError};
pub use filter::{Filter, FilterBuilder};
pub use parser::{FileEncodingHint, LogIterator, LogParser, LogParserBuilder};
pub use record::{DurationValue, ExecutionTime, Sqllog};

#[cfg(feature = "async")]
pub mod async_api;
#[cfg(feature = "async")]
pub use async_api::{AsyncError, AsyncLogParser};

/// 打开 SQL 日志文件，自动探测编码并按顺序返回记录。
///
/// 文件打开或编码探测时的 I/O 错误由本函数返回。读取和解析记录时的错误由迭代器返回。
/// 需要指定编码时可使用 [`LogParserBuilder`]。
pub fn records(path: impl AsRef<std::path::Path>) -> Result<LogIterator, ParseError> {
    LogParserBuilder::new(path).build()?.iter()
}
