# Changelog

All notable changes to this project will be documented in this file.

## 未发布

- 分离记录切分、日志头解析和正文解码。修复 BOM 导致时间戳错位、带括号的应用名串入 SQL、标签后缩进丢失及超限记录吞掉后续错误的问题。
- `FileEncodingHint::Auto` 按元数据值分别解码，格式错误中的原始首行遵循指定编码策略。
- 修复 SQL 标识符被误当成指标、未知单位被当作毫秒、整数溢出导致其他指标丢失的问题。正整数行数越界取 `u32::MAX`，执行 ID 越界取 0。
- 校验日期和时间值，识别跨行 SQL 中的伪记录头，避免行注释中的重复指标覆盖真实值。同步与异步默认采用相同的编码采样规则。
- 同步和异步过滤共用错误透传逻辑。取消异步批量解析后，阻塞任务会在记录之间停止。
- 新增 `LogParserBuilder::records()` 和同步、异步构建器的 `max_record_bytes`。超过上限的记录返回 `ParseError::RecordTooLarge` 并保留起始行号。穷举匹配 `ParseError` 的调用方需处理新增变体。
- `AsyncLogParser::stream(capacity)` 支持有界队列、按序逐条接收结果及错误。批量调用仍可使用 `parse()`。
- 记录按输入缓冲区分块组装，末尾的执行指标在一次反向扫描中定位。大段有效 UTF-8 SQL 可复用原始分配，避免解析期间同时保存两份完整正文。
- 修复大日志的编码采样边界切断中文 UTF-8 字符时可能产生的乱码。首尾样本全为 ASCII 时，按完整字段判断编码。

## [3.0.0-dev.2] - 2026-12-02

- 新增 `records(path)?` 快捷入口，使用默认编码探测并逐条返回记录。
- `ExecutionTime::into_parts()` 返回原始耗时数值和单位。CSV 示例将原来的 `exec_time_ms` 列改为 `exec_time` 和 `exec_time_unit`。例如 `800(us)` 导出为 `800,us`，原始指标缺失时两列留空。
- 与 dev.1 在同机交替测试，两种日志各 5 万条，预热后计时 30 轮。单行和混合多行解析平均耗时分别增加 1.03% 和 0.09%，导出混合日志至空设备的平均耗时减少 52.58%。[测试记录](https://github.com/guangl/dm-database-parser-sqllog/pull/19)

## [3.0.0-dev.1]

- `Sqllog::source_exectime` 保存 EXECTIME 的原始值及 `(ms)` 或 `(us)` 单位，包含显式零耗时。已有毫秒过滤仍使用 `Sqllog::exectime`。直接构造 `Sqllog` 的调用方需补充新字段。

## [2.0.5] - 2026-12-01

### Fixed

- 修复开启 `EXECTIME_PREC_FLAG` 后，微秒耗时被当作毫秒、放大 1000 倍的问题。解析器逐条识别 `(ms)` 和 `(us)`，支持同一文件混用两种单位。`Sqllog::exectime` 和耗时过滤阈值均使用毫秒。

## [2.0.1] - 2026-05-31

### Changed

- **FilterBuilder API 精简**：移除使用率低的谓词方法，保留每个字段的核心过滤能力。
  - 字符串元数据字段（`ts`、`tag`、`ep`、`sess_id`、`thrd_id`、`username`、`trxid`、`statement`、`appname`、`client_ip`）只保留 `_eq` 方法
  - 数值字段（`exec_id`）只保留 `eq`；`rowcount` 保留 `eq/gt/lt`，移除 `between`
  - `sql` 字段保持完整的 `contains/eq/starts_with/ends_with`
  - `exec_time` 字段保持完整的 `gt/gte/lt/between`

### Added

- **`ts` 时间范围过滤**：新增 `ts_gt` / `ts_gte` / `ts_lt` / `ts_lte` / `ts_between`，基于字符串字典序（与 `YYYY-MM-DD HH:MM:SS.mmm` 格式时间顺序等价）。

## [2.0.0] - 2026-05-23

### Added

- **FilterBuilder**：56 个链式谓词方法，覆盖全部 14 个字段（ts、tag、ep、sess_id、thrd_id、username、trxid、statement、appname、client_ip、sql、exectime、rowcount、exec_id），AND 语义组合，通过 `Filter` 对象传入迭代器。
- **AsyncLogParser**（可选 feature `async`）：基于 tokio `spawn_blocking` 的异步封装，`AsyncLogParser::new(path).with_filter(filter).parse().await` 返回 `Vec<Sqllog>`。
- **`apply_filter` / `apply_filter_keep_errors`**：`LogIterator` 新增两个方法，支持将 `Filter` 应用于顺序迭代。
- 代码按功能分层：`parser/`、`filter/`、`async_api/`、`record.rs`、`error.rs`。

### Changed

- 模块结构重组，内部实现分拆至子目录，公开 API 不变。

## [1.1.0] - 2026-05-21

### Changed (Breaking)

- **Sqllog 扁平化**：`MetaParts` 和 `PerformanceMetrics` 结构体已移除，所有字段直接平铺到 `Sqllog`。
- **去除惰性解析**：所有字段在解析时一次性填充，不再有延迟方法。`body()`、`parse_meta()`、`parse_indicators()`、`parse_performance_metrics()`、`exec_time()`、`row_count()` 等方法全部移除，改为直接字段访问。
- **去除生命周期**：`Sqllog<'a>` → `Sqllog`，所有 `Cow<'a, str>` 替换为 `String`。
- **去除 unsafe**：移除所有 `unsafe` 代码块，全 safe Rust 实现。
- **去除 mmap**：`LogParser` 改用 `Vec<u8>` 持有文件内容，移除 `memmap2` 依赖。
- **去除并行迭代**：移除 `par_iter()`、`RecordIndex`、`index()`，移除 `rayon` 依赖。
- **去除 FromSqllog**：移除 `FromSqllog` trait。
- **LogParserBuilder 简化**：移除 `threads()` 和 `parallel_threshold()` 方法。
- **依赖精简**：移除 `memmap2`、`rayon`、`simdutf8`、`fast-float` 依赖。

### Migration

```rust
// before (v1.0)
let body = record.body();
let meta = record.parse_meta();
let pm = record.parse_performance_metrics();
let et = record.exec_time()?;

// after (v1.1)
let body = &record.sql;
let username = &record.username;
let exectime = record.exectime;
let rowcount = record.rowcount;
```

## [1.0.0] - 2026-05-19

### Added

- **`LogParserBuilder` 链式构建 API**
- **过滤方法**：`filter_by_exec_time`、`filter_by_sql_contains`
- **直接字段访问**：`exec_time()`、`row_count()`
- **`FromSqllog` trait**
- 独立运行示例

### Changed

- `ParseError` 增强：添加 `line_number` 字段
- 公开 API rustdoc 全覆盖

## [0.9.1] - 2026-04-13

### Changed
- 热路径性能优化（单线程 -20.5%）
- 依赖升级

## [0.9.0] - 2026-04-04

### Changed
- 最小化公开 API（破坏性变更）：子模块改为 `pub(crate)`

## [0.8.0] - 2026-04-04

### Added
- `LogParser::par_iter()` 基于 rayon 的并行迭代器

### Changed
- 性能优化（单线程 +33%）

## [0.7.0] - 2026-04-02

### Added
- `parse_performance_metrics()` 方法
- ORA tag 前缀自动去除
- 合并 `IndicatorsParts` 到 `PerformanceMetrics`

## [0.6.1] - 2026-01-31

### Added
- 文件级编码检测
- 提取方括号标签 `[SEL]`/`[ORA]`

### Fixed
- GB18030 编码解码问题

## [0.6.0] - 2025-12-02

### Changed
- 完全惰性解析重构
- 性能提升至 >400 万条/秒

## [0.5.0] - 2025-11-29

### Changed
- 引入 `Cow` 实现零拷贝解析

## Earlier versions

See git history for versions prior to 0.5.0.
