//! 异步 API：基于 tokio 的非阻塞日志解析器。
//!
//! 通过 [`AsyncLogParser`] 在 tokio blocking 线程池中执行同步解析，
//! 可选择逐条接收记录或一次收集全部匹配结果。

use std::num::NonZeroUsize;
use std::path::Path;

use crate::{FileEncodingHint, Filter, LogParserBuilder, ParseError, Sqllog};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

/// 异步日志解析器。
///
/// 通过 `tokio::task::spawn_blocking` 在阻塞线程池中调用同步 [`LogParserBuilder`]，
/// 通过 [`stream`](Self::stream) 逐条交付记录，或通过 [`parse`](Self::parse)
/// 一次收集全部匹配项。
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

    /// 限制单条原始日志记录的字节数，与同步构建器的
    /// [`max_record_bytes`](LogParserBuilder::max_record_bytes) 采用相同计数规则。
    pub fn max_record_bytes(mut self, bytes: usize) -> Self {
        self.builder = self.builder.max_record_bytes(bytes);
        self
    }

    /// 设置组合过滤器，消费 self 并返回新实例（链式调用）。
    pub fn with_filter(mut self, filter: Filter) -> Self {
        self.filter = Some(filter);
        self
    }

    /// 按文件顺序逐条读取匹配的记录。解析任务最多缓存 `capacity` 个待接收结果，
    /// 队列满时等待消费端腾出空间。队列之外，解析器还持有当前记录及读取缓冲区。
    /// 丢弃返回的句柄会解除发送等待，生产者在记录之间检查消费端是否已关闭。
    ///
    /// 打开失败由第一次 [`recv()`](AsyncLogStream::recv) 返回。
    /// 过滤器会透传记录错误，消费端可继续读取下一条。
    ///
    /// ```rust,no_run
    /// # #[tokio::main(flavor = "current_thread")]
    /// # async fn main() -> Result<(), dm_database_parser_sqllog::AsyncError> {
    /// use dm_database_parser_sqllog::AsyncLogParser;
    /// use std::num::NonZeroUsize;
    ///
    /// let mut logs = AsyncLogParser::new("sqllog.txt").stream(NonZeroUsize::new(8).unwrap());
    /// while let Some(result) = logs.recv().await {
    ///     let log = result?;
    ///     println!("{} | {}", log.ts, log.sql);
    /// }
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Panics
    ///
    /// 在 Tokio 运行时外调用时会 panic。
    pub fn stream(self, capacity: NonZeroUsize) -> AsyncLogStream {
        let capacity = capacity.get().min(tokio::sync::Semaphore::MAX_PERMITS);
        let (sender, receiver) = mpsc::channel(capacity);
        let worker = tokio::task::spawn_blocking(move || {
            if sender.is_closed() {
                return Ok(());
            }
            let mut records = self.builder.records()?;
            while !sender.is_closed() {
                let Some(item) = records.next() else { break };
                if let (Some(filter), Ok(record)) = (&self.filter, &item)
                    && !filter.matches(record)
                {
                    continue;
                }
                if sender.blocking_send(item).is_err() {
                    break;
                }
            }
            Ok(())
        });
        AsyncLogStream {
            receiver,
            worker: Some(worker),
        }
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
            let records = self.builder.records()?;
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

/// [`AsyncLogParser::stream`] 返回的有界记录接收端。
#[must_use = "use recv() to consume the log records"]
pub struct AsyncLogStream {
    receiver: mpsc::Receiver<Result<Sqllog, ParseError>>,
    worker: Option<JoinHandle<Result<(), ParseError>>>,
}

impl AsyncLogStream {
    /// 返回下一条记录或错误，所有结果都已交付时返回 `None`。
    /// 生产者任务 panic 时，在已入队的记录之后返回一次 [`AsyncError::Panic`]。
    pub async fn recv(&mut self) -> Option<Result<Sqllog, AsyncError>> {
        if let Some(item) = self.receiver.recv().await {
            return Some(item.map_err(AsyncError::Parse));
        }
        // recv 可能被 select! 取消，等待完成前须保留 JoinHandle。
        let result = self.worker.as_mut()?.await;
        self.worker = None;
        match result {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(Err(AsyncError::Parse(error))),
            Err(error) => Some(Err(AsyncError::Panic(error.to_string()))),
        }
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
