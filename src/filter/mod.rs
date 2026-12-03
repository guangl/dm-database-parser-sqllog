mod adapter;
mod builder;

pub use builder::{Filter, FilterBuilder};

use crate::Sqllog;

fn exec_time_at_least(min_ms: f32) -> impl Fn(&Sqllog) -> bool {
    move |record| record.exectime >= min_ms
}

fn sql_contains(pattern: String) -> impl Fn(&Sqllog) -> bool {
    move |record| record.sql.contains(&pattern)
}
