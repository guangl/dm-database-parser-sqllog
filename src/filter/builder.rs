//! 链式过滤器构建器。
//!
//! 通过 [`FilterBuilder`] 链式添加谓词，调用 [`FilterBuilder::build`] 生成 [`Filter`]。
//! 所有条件以 AND 语义组合，单次迭代无中间分配，与 `LogParser::iter()` 无缝集成。

use crate::{ParseError, Sqllog};

type Predicate = Box<dyn Fn(&Sqllog) -> bool + Send + Sync>;

/// 组合过滤器，持有所有谓词的 AND 组合。
///
/// 通过 [`FilterBuilder`] 构建，不能直接实例化。
/// 对记录调用 [`matches`](Filter::matches) 时，所有谓词均须通过（AND 短路求值）。
pub struct Filter {
    predicates: Vec<Predicate>,
}

impl Filter {
    /// 对给定记录运行所有谓词，全部通过返回 `true`（AND 语义，短路求值）。
    #[inline]
    pub fn matches(&self, record: &Sqllog) -> bool {
        self.predicates.iter().all(|pred| pred(record))
    }

    // 保留错误的同步适配器、异步批量和异步流共用此判断。
    pub(crate) fn matches_or_error(&self, item: &Result<Sqllog, ParseError>) -> bool {
        match item {
            Ok(record) => self.matches(record),
            Err(_) => true,
        }
    }
}

/// 链式构建组合过滤器。
///
/// 所有条件以 AND 语义组合，调用 [`build`](FilterBuilder::build) 生成 [`Filter`]。
///
/// # 示例
///
/// ```rust,no_run
/// use dm_database_parser_sqllog::FilterBuilder;
///
/// let filter = FilterBuilder::new()
///     .exec_time_gt(100.0)
///     .sql_contains("SELECT")
///     .build();
/// ```
#[derive(Default)]
pub struct FilterBuilder {
    predicates: Vec<Predicate>,
}

impl FilterBuilder {
    /// 创建一个空的 `FilterBuilder`（无任何谓词）。
    pub fn new() -> Self {
        Self::default()
    }

    /// 消费 builder，产出可复用的 [`Filter`]。
    pub fn build(self) -> Filter {
        Filter {
            predicates: self.predicates,
        }
    }

    fn add<F>(mut self, pred: F) -> Self
    where
        F: Fn(&Sqllog) -> bool + Send + Sync + 'static,
    {
        self.predicates.push(Box::new(pred));
        self
    }

    fn string_eq(
        self,
        field: impl Fn(&Sqllog) -> &str + Send + Sync + 'static,
        value: impl Into<String>,
    ) -> Self {
        let value = value.into();
        self.add(move |record| field(record) == value)
    }

    // 时间戳采用固定宽度，按字典序比较。

    /// 时间戳晚于指定值（严格大于）。
    pub fn ts_gt(self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.add(move |r| r.ts > value)
    }

    /// 时间戳晚于或等于指定值。
    pub fn ts_gte(self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.add(move |r| r.ts >= value)
    }

    /// 时间戳早于指定值（严格小于）。
    pub fn ts_lt(self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.add(move |r| r.ts < value)
    }

    /// 时间戳早于或等于指定值。
    pub fn ts_lte(self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.add(move |r| r.ts <= value)
    }

    /// 时间戳在闭区间 `[start, end]` 内。
    ///
    /// # Panics
    /// 当 `start > end` 时 panic。
    pub fn ts_between(self, start: impl Into<String>, end: impl Into<String>) -> Self {
        let start = start.into();
        let end = end.into();
        assert!(
            start <= end,
            "ts_between: start ({start}) must be <= end ({end})"
        );
        let range = start..=end;
        self.add(move |r| range.contains(&r.ts))
    }

    /// tag 字段等于指定值。
    pub fn tag_eq(self, value: impl Into<String>) -> Self {
        let value = value.into();
        self.add(move |r| r.tag.as_deref() == Some(&value))
    }

    /// EP 等于指定值。
    pub fn ep_eq(self, value: u8) -> Self {
        self.add(move |r| r.ep == value)
    }

    /// sess_id 等于指定值。
    pub fn sess_id_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.sess_id, value)
    }

    /// thrd_id 等于指定值。
    pub fn thrd_id_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.thrd_id, value)
    }

    /// username 等于指定值。
    pub fn username_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.username, value)
    }

    /// trxid 等于指定值。
    pub fn trxid_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.trxid, value)
    }

    /// statement 等于指定值。
    pub fn statement_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.statement, value)
    }

    /// appname 等于指定值。
    pub fn appname_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.appname, value)
    }

    /// client_ip 等于指定值。
    pub fn client_ip_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.client_ip, value)
    }

    /// SQL 语句包含指定子串。
    pub fn sql_contains(self, pattern: impl Into<String>) -> Self {
        self.add(super::sql_contains(pattern.into()))
    }

    /// SQL 语句等于指定值。
    pub fn sql_eq(self, value: impl Into<String>) -> Self {
        self.string_eq(|r| &r.sql, value)
    }

    /// SQL 语句以指定前缀开头。
    pub fn sql_starts_with(self, prefix: impl Into<String>) -> Self {
        let prefix = prefix.into();
        self.add(move |r| r.sql.starts_with(&prefix))
    }

    /// SQL 语句以指定后缀结尾。
    pub fn sql_ends_with(self, suffix: impl Into<String>) -> Self {
        let suffix = suffix.into();
        self.add(move |r| r.sql.ends_with(&suffix))
    }

    /// 执行时间大于 min_ms 毫秒（严格不等）。
    ///
    /// 参数单位为毫秒；f32 精度约 7 位有效数字，不提供 `exec_time_eq` 方法以避免误用。
    pub fn exec_time_gt(self, min_ms: f32) -> Self {
        self.add(move |r| r.exectime > min_ms)
    }

    /// 执行时间大于等于 min_ms 毫秒（含边界）。
    ///
    /// 与 [`LogIterator::filter_by_exec_time`](crate::LogIterator::filter_by_exec_time) 语义一致（`>=`）。
    /// 参数单位为毫秒；f32 精度约 7 位有效数字。
    pub fn exec_time_gte(self, min_ms: f32) -> Self {
        self.add(super::exec_time_at_least(min_ms))
    }

    /// 执行时间小于 max_ms 毫秒。
    ///
    /// 参数单位为毫秒；f32 精度约 7 位有效数字，不提供 `exec_time_eq` 方法以避免误用。
    pub fn exec_time_lt(self, max_ms: f32) -> Self {
        self.add(move |r| r.exectime < max_ms)
    }

    /// 执行时间在闭区间 `[min_ms, max_ms]` 毫秒内。
    ///
    /// 参数单位为毫秒；f32 精度约 7 位有效数字，不提供 `exec_time_eq` 方法以避免误用。
    ///
    /// # Panics
    /// 当 `min_ms > max_ms` 时 panic。
    pub fn exec_time_between(self, min_ms: f32, max_ms: f32) -> Self {
        assert!(
            min_ms <= max_ms,
            "exec_time_between: min_ms ({min_ms}) must be <= max_ms ({max_ms})"
        );
        let range = min_ms..=max_ms;
        self.add(move |r| range.contains(&r.exectime))
    }

    /// 影响行数等于指定值。
    pub fn rowcount_eq(self, value: u32) -> Self {
        self.add(move |r| r.rowcount == value)
    }

    /// 影响行数大于指定值。
    pub fn rowcount_gt(self, value: u32) -> Self {
        self.add(move |r| r.rowcount > value)
    }

    /// 影响行数小于指定值。
    pub fn rowcount_lt(self, value: u32) -> Self {
        self.add(move |r| r.rowcount < value)
    }

    /// 执行 ID 等于指定值。
    pub fn exec_id_eq(self, value: i64) -> Self {
        self.add(move |r| r.exec_id == value)
    }
}

#[cfg(test)]
mod tests;
