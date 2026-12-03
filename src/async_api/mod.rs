//! 异步 API：基于 tokio 的非阻塞日志解析器。
//!
//! 通过 [`AsyncLogParser`] 在 tokio blocking 线程池中执行同步解析，
//! 暴露 `async fn parse()` 接口，不阻塞异步运行时。

use std::path::Path;

use crate::{FileEncodingHint, Filter, LogParserBuilder, ParseError, Sqllog};

/// 异步日志解析器。
///
/// 通过 `tokio::task::spawn_blocking` 在阻塞线程池中调用同步 [`LogParserBuilder`]，
/// 对调用方暴露 `async fn parse()` 接口，不阻塞异步运行时线程。
///
/// # 示例
///
/// ```rust,no_run
/// # #[cfg(feature = "async")]
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use dm_database_parser_sqllog::AsyncLogParser;
///
/// let records = AsyncLogParser::new("sqllog.txt").parse().await?;
/// println!("解析到 {} 条记录", records.len());
/// # Ok(())
/// # }
/// ```
pub struct AsyncLogParser {
    builder: LogParserBuilder,
    filter: Option<Filter>,
}

impl AsyncLogParser {
    /// 创建一个新的 `AsyncLogParser`，使用默认编码（自动探测）。
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            // 异步入口默认对每条记录的字段分别尝试 UTF-8 和 GB18030。
            builder: LogParserBuilder::new(path).encoding_hint(FileEncodingHint::Auto),
            filter: None,
        }
    }

    /// 设置文件编码提示，消费 self 并返回新实例（链式调用）。
    pub fn encoding_hint(mut self, hint: FileEncodingHint) -> Self {
        self.builder = self.builder.encoding_hint(hint);
        self
    }

    /// 设置组合过滤器，消费 self 并返回新实例（链式调用）。
    pub fn with_filter(mut self, filter: Filter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// 在阻塞线程池中解析日志文件，返回所有匹配的记录。
    ///
    /// 行为与同步 [`LogIterator`](crate::LogIterator) 一致：
    /// 任意一条记录解析失败即返回 `Err`，不会静默丢弃错误记录。
    ///
    /// # 错误
    ///
    /// - [`AsyncError::Parse`]：文件不存在、格式错误、或任意记录解析失败
    /// - [`AsyncError::Panic`]：阻塞任务内部 panic
    ///
    /// # Panics
    ///
    /// 在 Tokio 运行时外轮询此 future 时，`spawn_blocking` 会 panic。
    pub async fn parse(self) -> Result<Vec<Sqllog>, AsyncError> {
        tokio::task::spawn_blocking(move || -> Result<Vec<Sqllog>, ParseError> {
            let records = self.builder.into_iter()?;
            match self.filter {
                Some(filter) => records.apply_filter_keep_errors(filter).collect(),
                None => records.collect(),
            }
        })
        .await
        .map_err(|e| AsyncError::Panic(e.to_string()))?
        .map_err(AsyncError::Parse)
    }
}

/// 异步解析错误。
#[derive(Debug, thiserror::Error)]
pub enum AsyncError {
    /// 底层同步解析失败。
    #[error("parse error: {0}")]
    Parse(#[from] ParseError),

    /// 阻塞任务内部发生 panic。
    #[error("blocking task panicked: {0}")]
    Panic(String),
}

#[cfg(test)]
mod tests;
