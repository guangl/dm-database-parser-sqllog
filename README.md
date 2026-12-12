# dm-database-parser-sqllog

> **停止维护**：由于达梦数据库不支持 Rust 以及 macOS，所以本仓库不再进行更新。

[![Crates.io](https://img.shields.io/crates/v/dm-database-parser-sqllog.svg)](https://crates.io/crates/dm-database-parser-sqllog)
[![Documentation](https://docs.rs/dm-database-parser-sqllog/badge.svg)](https://docs.rs/dm-database-parser-sqllog)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

一个高性能的达梦数据库 SQL 日志解析库。支持全字段链式 FilterBuilder、tokio 异步接口和顺序迭代，所有字段在解析时一次性填充，直接通过 `Sqllog` 的公开字段访问。

> **注意：** 本库与达梦数据库 sqllog 的输出格式绑定，**不同版本的达梦数据库可能产生格式不同的日志文件**，字段顺序、分隔符或新增字段均可能导致解析失败或字段错位。本仓库已停止维护，不再跟进格式变更或处理新的解析问题。

[中文使用指南](https://guangl.github.io/dm-database-parser-sqllog/) · [报错与处理指南](docs/troubleshooting.md) · [版本变更](CHANGELOG.md)

## 安装

```toml
[dependencies]
dm-database-parser-sqllog = "3.0.0-dev.2"
```

使用下方异步示例时，依赖配置如下。

```toml
[dependencies]
dm-database-parser-sqllog = { version = "3.0.0-dev.2", features = ["async"] }
tokio = { version = "1", features = ["rt", "macros"] }
```

## 快速开始

以下示例使用 3.0.0-dev.2 预发布版。

### 基础解析

```rust,no_run
use dm_database_parser_sqllog::records;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for result in records("sqllog.txt")? {
        match result {
            Ok(sqllog) => println!("{} | {} | {}", sqllog.ts, sqllog.username, sqllog.sql),
            Err(e) => eprintln!("解析错误: {}", e),
        }
    }
    Ok(())
}
```

### FilterBuilder 过滤

```rust,no_run
use dm_database_parser_sqllog::{FilterBuilder, records};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = FilterBuilder::new()
        .username_eq("SYSDBA")
        .exec_time_gt(100.0)
        .sql_contains("SELECT")
        .build();

    for record in records("sqllog.txt")?.apply_filter_keep_errors(filter) {
        let sqllog = record?;
        println!("{}ms - {}", sqllog.exectime, sqllog.sql);
    }
    Ok(())
}
```

### AsyncLogParser（需要 feature `async`）

```rust,no_run
use dm_database_parser_sqllog::{AsyncLogParser, FilterBuilder};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let filter = FilterBuilder::new()
        .exec_time_gt(50.0)
        .build();

    let records = AsyncLogParser::new("sqllog.txt")
        .with_filter(filter)
        .parse()
        .await?;

    println!("共 {} 条慢查询", records.len());
    Ok(())
}
```

### 批量导出

从本仓库根目录运行 `cargo run --example batch_export -- sqllog.txt > records.csv` 可逐条导出 CSV。`exec_time` 和 `exec_time_unit` 分别保存耗时数值和日志单位。例如，`800(us)` 写作 `800,us`，`1.5(ms)` 写作 `1.5,ms`。耗时缺失或无法识别时，两列留空。

## 大日志排查（当前仓库源码）

同步调用方可用 `LogParserBuilder::new(path).max_record_bytes(bytes).records()?`。上限按解码前的字节数计算，包含记录头、指标和内部换行，文件开头的 UTF-8 BOM 和记录末尾的 LF 或 CRLF 不计入上限。默认接受任意长度。超限返回一次 `ParseError::RecordTooLarge { line_number, max_bytes }`，下一次迭代继续读取下一条记录。

如果需要完整读取一条正文为 100 MiB 的 SQL，可直接使用 `records(path)?`，也可为整条记录留足空间，例如 `.max_record_bytes(128 * 1024 * 1024)`。返回值 `Sqllog::sql` 持有完整的 UTF-8 字符串。大段有效 UTF-8 正文可复用输入缓冲区；GB18030 中文转为 UTF-8 时可能变长，转码期间还需保存原始字节。逐条处理并释放结果，可以避免多条大 SQL 同时驻留。

启用 `async` 后，下面的函数每次只消费一条记录。队列最多存放 8 个待接收结果，队列满时解析线程会等待。单条记录上限、队列容量和调用方保留的结果数量共同影响进程内存。

```rust,no_run
use dm_database_parser_sqllog::{AsyncError, AsyncLogParser, ParseError};
use std::num::NonZeroUsize;

async fn inspect(path: &str) -> Result<(), AsyncError> {
    let mut logs = AsyncLogParser::new(path)
        .max_record_bytes(1024 * 1024)
        .stream(NonZeroUsize::new(8).unwrap());
    while let Some(item) = logs.recv().await {
        match item {
            Ok(log) => println!("{} | {}", log.ts, log.sql),
            Err(AsyncError::Parse(ParseError::RecordTooLarge { line_number, .. })) => {
                eprintln!("第 {line_number} 行的记录超过 1 MiB，已跳过");
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}
```

### 记录边界和编码

解析器校验 `20YY-MM-DD HH:MM:SS.mmm` 的日期和时间。遇到超限记录或未闭合的 SQL 引号、块注释时，解析器会检查候选行开头最多 512 字节，结合时间戳、元数据和 SQL 内容判断是否恢复读取。若多行 SQL 原样嵌入另一条完整日志，两种解释都可能成立，建议核对原始文件。

同步和异步入口默认抽样检查文件头尾。样本显示存在混合编码时，解析器按记录判断 UTF-8 和 GB18030。部分字节序列在两种编码中都合法，已知文件编码时可以显式调用 `.encoding_hint(FileEncodingHint::Gb18030)` 或 `.encoding_hint(FileEncodingHint::Utf8)`。显式传入 `FileEncodingHint::Auto` 会跳过采样，逐字段优先尝试 UTF-8。

同一尾段的重复指标取首次值。超出 `i64` 范围的整数执行 ID 与缺失值一样返回 `0`，其他有效指标继续解析。

## 主要特点

- **FilterBuilder**：支持链式组合字段过滤条件，AND 语义组合
- **AsyncLogParser**：可选 `async` feature，基于 tokio 的异步解析接口
- **简洁直接**：所有字段在 `Sqllog` 上直接访问，无需调用方法解析
- **零 unsafe**：全 safe Rust 实现
- **GB18030 自动检测**：自动识别文件编码（UTF-8 或 GB18030）
- **错误处理**：`ParseError` 包含行号和原始数据，便于调试

## Sqllog 字段

开启 `EXECTIME_PREC_FLAG` 后，解析器会按每条记录的 `EXECTIME` 单位将微秒换算为毫秒。例如，`1500(us)` 和 `1.5(ms)` 的 `Sqllog::exectime` 都是 `1.5`，耗时过滤阈值也统一使用毫秒。

```rust
pub struct Sqllog {
    pub ts: String,             // 时间戳
    pub tag: Option<String>,    // 标签 [SEL]/[ORA]
    pub ep: u8,                 // EP 编号
    pub sess_id: String,        // 会话 ID
    pub thrd_id: String,        // 线程 ID
    pub username: String,       // 用户名
    pub trxid: String,          // 事务 ID
    pub statement: String,      // 语句 ID
    pub appname: String,        // 应用名称
    pub client_ip: String,      // 客户端 IP
    pub sql: String,            // SQL 语句体
    pub exectime: f32,          // 执行时间 (ms)
    pub source_exectime: Option<ExecutionTime>, // 原始耗时，可用 into_parts() 取出数值和单位
    pub rowcount: u32,          // 影响行数，超出 u32 范围的正整数取 u32::MAX
    pub exec_id: i64,           // 执行 ID，缺失或整数越界时为 0
}
```

## API 概览

- `records(path)` — 自动探测编码，逐条读取日志
- `LogParserBuilder::new(path).encoding_hint(hint).build()` — 构建同步解析器
- `parser.iter()` — 打开日志文件，成功后返回逐条产生 `Result<Sqllog, ParseError>` 的迭代器
- `.skip_errors()` / `.filter_by_exec_time(ms)` / `.filter_by_sql_contains(pattern)` / `.apply_filter(filter)` — 链式过滤
- `FilterBuilder::new().<field_predicate>()....build()` — 构建组合过滤器
- `AsyncLogParser::new(path).with_filter(filter).parse().await` — 异步批量解析（`features = ["async"]`）

完整文档见 [docs.rs/dm-database-parser-sqllog](https://docs.rs/dm-database-parser-sqllog/3.0.0-dev.2/dm_database_parser_sqllog/)。

## 许可证

MIT License — 详见 [LICENSE](LICENSE) 文件
