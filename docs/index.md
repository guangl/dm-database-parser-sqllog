---
title: 达梦 SQL 日志解析库使用指南
lang: zh-CN
---

# 达梦 SQL 日志解析库使用指南

`dm-database-parser-sqllog` 是一个 Rust 库，可以从达梦 SQL 日志逐条读取 SQL、执行耗时及会话信息。基础示例适用于预发布版 `3.0.0-dev.2`。标注“当前源码”的功能可在本地检出中使用。

遇到解析错误、记录缺失或示例程序异常退出时，请查阅[报错与处理指南](troubleshooting.md)。

## 安装并读取日志

在 Rust 项目中运行：

```sh
cargo add dm-database-parser-sqllog@=3.0.0-dev.2
```

下面的程序自动探测文件编码，逐条输出有耗时指标的 SQL。第一个 `?` 处理文件打开和编码探测错误，循环中的 `?` 处理当前记录的错误。

```rust
use dm_database_parser_sqllog::{ParseError, records};

fn main() -> Result<(), ParseError> {
    for result in records("sqllog.txt")? {
        let log = result?;
        if let Some(time) = log.source_exectime {
            let (value, unit) = time.into_parts();
            println!("{} | {value} {unit} | {}", log.ts, log.sql);
        }
    }
    Ok(())
}
```

## 选择读取方式（当前源码）

| 入口 | 默认编码策略 | 读取与错误处理 |
| --- | --- | --- |
| `records(path)` 或 `LogParserBuilder::records()` | 采样文件头尾 | 采样和读取使用同一文件句柄，逐条返回记录或错误 |
| `LogParserBuilder::build()` 后调用 `iter()` | 构建时采样，后续复用 | 每次 `iter()` 重新打开路径，适合重复读取或日志轮转 |
| `AsyncLogParser::parse()` | 逐字段判断 | 收集匹配记录，遇到首个错误就返回 |
| `AsyncLogParser::stream(capacity)` | 逐字段判断 | 按序交付匹配记录和错误，遇到格式或长度错误后可继续接收 |

同步入口默认采样文件开头最多 64 KiB 和末尾最多 4 KiB。若同一文件混有 UTF-8 和 GB18030，可显式设置 `.encoding_hint(FileEncodingHint::Auto)`，跳过采样并在解码时优先尝试 UTF-8。同步和异步入口均支持该设置。

## 选择耗时字段

展示或导出日志时，使用 `source_exectime` 保留原始单位。跨记录筛选慢 SQL 时，使用以毫秒计的 `exectime`。同一文件可以同时包含微秒和毫秒记录。

| 日志中的 EXECTIME | 原始数值 | 原始单位 | exectime（毫秒） |
| --- | ---: | --- | ---: |
| `800(us)` | 800 | us | 0.8 |
| `1.5(ms)` | 1.5 | ms | 1.5 |
| `0(us)` | 0 | us | 0 |
| 缺失 | 空 | 空 | 0 |

`source_exectime` 在指标缺失、数值无效或单位未知时返回 `None`。从仓库根目录运行下列示例，可将数值和单位分别写入 CSV 的 `exec_time` 和 `exec_time_unit` 两列。这两列在 `None` 时留空。

```sh
cargo run --release --example batch_export -- sqllog.txt > records.csv
```

## 筛选慢 SQL 并保留解析错误

下例保留耗时至少 100 ms 的记录。遇到格式错误时，会报告错误并继续处理后续可读记录。

```rust
use dm_database_parser_sqllog::{FilterBuilder, ParseError, records};

fn main() -> Result<(), ParseError> {
    let slow = FilterBuilder::new().exec_time_gte(100.0).build();
    for result in records("sqllog.txt")?.apply_filter_keep_errors(slow) {
        match result {
            Ok(log) => println!("{} ms | {}", log.exectime, log.sql),
            Err(err) => eprintln!("{err}"),
        }
    }
    Ok(())
}
```

## 在上游应用中限制解析内存（当前源码）

同步应用可在一次打开文件时同时指定编码和记录上限。下面的示例统计成功解析的记录数和超限记录数，其他错误交由调用方处理。

```rust
use dm_database_parser_sqllog::{LogParserBuilder, ParseError};

fn count(path: &str) -> Result<(usize, usize), ParseError> {
    let logs = LogParserBuilder::new(path).max_record_bytes(1024 * 1024).records()?;
    let (mut parsed, mut oversized) = (0, 0);
    for item in logs {
        match item {
            Ok(_) => parsed += 1,
            Err(ParseError::RecordTooLarge { .. }) => oversized += 1,
            Err(err) => return Err(err),
        }
    }
    Ok((parsed, oversized))
}
```

上限按原始字节数计算，包含记录头和内部换行，扣除最后的 LF 或 CRLF。省略 `max_record_bytes` 时接受任意长度的记录。异步应用可用 `AsyncLogParser::stream` 指定排队结果数，通过 `recv().await` 逐条处理。需要一次拿到所有匹配结果时，`parse().await` 会将这些记录收集到内存。

## 版本与接口

从 2.x 升级时，如果业务代码通过结构体字面量创建 `Sqllog`，需要补上 `source_exectime` 字段。手动创建且没有原始耗时的记录可填 `None`。已有的毫秒过滤阈值可以继续使用。

[API 文档](https://docs.rs/dm-database-parser-sqllog/3.0.0-dev.2/dm_database_parser_sqllog/) · [变更日志](https://github.com/guangl/dm-database-parser-sqllog/blob/main/CHANGELOG.md) · [crates.io](https://crates.io/crates/dm-database-parser-sqllog/3.0.0-dev.2)
