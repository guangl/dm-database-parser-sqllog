use crate::{Filter, LogIterator, ParseError, Sqllog};

impl LogIterator {
    /// 返回一个跳过解析错误的迭代器。
    pub fn skip_errors(self) -> impl Iterator<Item = Sqllog> {
        self.filter_map(Result::ok)
    }

    /// 保留执行时间大于等于 `min_ms` 毫秒的记录，跳过解析错误。
    pub fn filter_by_exec_time(
        self,
        min_ms: f32,
    ) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        self.matching_records(super::exec_time_at_least(min_ms))
    }

    /// 保留 SQL 语句体包含 `pattern` 的记录，跳过解析错误。
    pub fn filter_by_sql_contains(
        self,
        pattern: &str,
    ) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        self.matching_records(super::sql_contains(pattern.to_owned()))
    }

    /// 应用 FilterBuilder 产出的组合过滤器，错误记录被丢弃。
    pub fn apply_filter(self, filter: Filter) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        self.matching_records(move |record| filter.matches(record))
    }

    /// 应用 FilterBuilder 产出的组合过滤器，错误记录透传。
    pub fn apply_filter_keep_errors(
        self,
        filter: Filter,
    ) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        self.filter_until(Some(filter), || false)
    }

    // 在取每条原始记录前检查取消，连续未命中过滤条件时也能及时停止。
    pub(crate) fn filter_until(
        mut self,
        filter: Option<Filter>,
        mut cancelled: impl FnMut() -> bool,
    ) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        std::iter::from_fn(move || if cancelled() { None } else { self.next() }).filter(
            move |item| match (&filter, item) {
                (Some(filter), Ok(record)) => filter.matches(record),
                _ => true,
            },
        )
    }

    fn matching_records(
        self,
        matches: impl Fn(&Sqllog) -> bool,
    ) -> impl Iterator<Item = Result<Sqllog, ParseError>> {
        self.filter(move |item| item.as_ref().is_ok_and(&matches))
    }
}
