# 达梦 SQL 日志解析库报错与处理指南

适用于当前仓库实现（基于 `3.0.0-dev.2` 之后的源码更新）。使用 Rust API 时按错误枚举匹配，库没有统一的数字返回码。在终端运行仓库示例或维护脚本时，按后文的进程退出码排查。达梦数据库执行 SQL 时返回的服务器错误码由数据库提供，与这里的日志文件解析结果独立。

## Rust API 错误速查

表中的消息是用 `{err}` 打印的文本。示例程序把系统错误以 ERROR 级别输出到标准错误。

| 返回值 | Description / 可见消息 | 如何解决 |
| --- | --- | --- |
| `ParseError::IoError(String)` | `IO error: [SQLLOG-IO-xxx] <描述> target=<目标>；<系统消息>；<处理提示>`。打开文件、探测编码时读取或定位文件、迭代中读取下一行都可能失败。 | 记录传给解析器的路径及系统消息。提示文件不存在时，核对当前工作目录、文件名和日志轮转后的实际路径；权限不足时，用运行程序的账号检查文件读取权限和父目录访问权限；定位文件失败时，将输入完整复制到可读取的普通文件再解析。 |
| `ParseError::FileNotFound { path }` | `file not found or inaccessible: <path>`。枚举中定义了此项，当前文件打开路径实际返回上面的 `IoError`。 | 调用方处理缺失文件时要覆盖 `IoError`。若上层直接报告此项，用消息中的路径核对文件位置及权限。 |
| `ParseError::InvalidFormat { line_number, raw }` | `invalid format at line <N> \| raw: <首行>`。记录首行不足 23 字节、时间戳格式不符，或时间戳之后未找到配对的元数据括号。当前源码按所选编码策略解码报错首行。 | 按下节查看原文件第 N 行，对照同版本达梦产生的完整记录。检查文件是否从 SQL 中途截取、是否混入其他日志、元数据是否被截断。重新提取时保留整条多行 SQL。 |
| `ParseError::RecordTooLarge { line_number, max_bytes }` | `record at line <N> exceeds the limit of <B> bytes`。原始记录超过配置的字节上限。 | 从第 N 行核查原文。继续迭代可读取后续记录；要解析该条记录，可提高 `max_record_bytes` 后重新打开。 |
| `AsyncError::Parse(ParseError)` | `parse error: <底层错误>`。批量 `parse()` 遇到首个错误即结束。逐条 `stream()` 透传错误，过滤器也保留错误。 | 展开内部 `ParseError`。要保留其余可读记录，可遍历同步迭代器，或在异步接收端的 `recv().await` 循环中处理格式或超限错误并继续读取。 |
| `AsyncError::Panic(String)` | `blocking task panicked: <任务消息>`。等待 Tokio 阻塞任务时收到 `JoinError`。 | 阅读完整任务消息。若提示 panic，在同一输入上设置 `RUST_BACKTRACE=1` 重跑并定位栈帧；若提示任务取消，检查调用方是否提前关闭运行时。 |

**判断 I/O 失败的位置。** `records(path)?` 和 `LogParserBuilder::records()?` 都在同一个文件句柄上完成探测和读取。手动调用 builder 时，默认的 `build()?` 会打开文件并抽样，`iter()?` 会再次打开文件；显式设置 `encoding_hint(...)` 会跳过构建时探测。两次打开之间若发生轮转，即使构建成功，创建迭代器仍可能失败。迭代中发生 I/O 错误后，同一个迭代器会结束。恢复可读性后从稳定副本重读，已导出的部分需要避免重复导入。

## 磁盘、文件和网络存储错误速查

在 macOS 上，无权读取输入文件时可以看到如下诊断。项目码 `SQLLOG-IO-001` 表示打开输入失败，`os error 13` 说明系统拒绝访问，示例进程退出码为 `1`。系统提供的原始消息和数字保存在 `ParseError::IoError(String)` 文本里。没有原生错误码时只显示系统消息。

```text
[ERROR dm_database_parser_sqllog::io] IO error: [SQLLOG-IO-001] 打开输入失败 target="sqllog.txt"；Permission denied (os error 13)；检查运行账号的文件、目录和共享访问权限
```

| 项目码 | 失败操作 |
| --- | --- |
| `SQLLOG-IO-001` | 打开输入文件（包括编码探测前打开、迭代前再次打开） |
| `SQLLOG-IO-002` | 读取编码样本或日志记录 |
| `SQLLOG-IO-003` | 探测编码时定位文件 |
| `SQLLOG-IO-004` | 写入输出或创建基准临时文件 |
| `SQLLOG-IO-005` | 刷新 CSV 输出缓冲区 |

**在哪里看日志。** 库在故障发生处通过 Rust 的 `log` 接口发出一条 ERROR 事件，target 为 `dm_database_parser_sqllog::io`。宿主程序须初始化日志后端并允许该 target 的 ERROR 级别；已有日志系统的应用可直接将该 target 收进自己的日志文件。没有后端时，调用方仍收到错误返回值。异步包装不会重复记录同一故障。示例程序自带 stderr 日志，可在项目根目录这样将诊断追加到文件，同时保持 CSV 输出独立：

```sh
cargo build --locked --example batch_export
./target/debug/examples/batch_export sqllog.txt 2>>parser-errors.log >records.csv
```

### 先确定是哪一步失败

| 出错位置 | 用户看到的消息 | 核对对象 |
| --- | --- | --- |
| 打开输入、探测编码、读取下一条记录 | 查找项目码 001、002 或 003，继续按系统消息和原始系统码排查。异步错误返回值外层还有 `parse error:`。 | 输入日志、其所在卷、运行账号。迭代中读失败会终止本次读取。 |
| shell 执行 `> records.csv` | shell 报输出路径和原因，如 `permission denied: records.csv`，有时只显示文字。 | 输出文件及其父目录。重定向打开失败时程序尚未启动，退出状态由 shell 给出。 |
| `batch_export` 写 CSV 或刷新 stdout | 写入报 004，刷新报 005，目标均为 `stdout`。缓冲输出可能直到最后一次刷新才报错。 | stdout 实际指向的磁盘、共享目录或下游进程。导出的 CSV 可能部分写成。 |
| `perf_full` 创建或写入临时文件 | ERROR 日志包含 004 和临时目录或文件路径。 | 系统临时目录所在卷的权限、可用空间及配额。临时目录和输入日志可能在不同卷上。 |

### Linux 和 macOS 系统错误码

下面列出上述路径可能遇到的系统错误。Linux 数值按 x86_64、AArch64 常用 ABI 列出。消息栏给出英文环境中的常见文字，系统语言、架构、文件系统和挂载驱动都可能影响实际返回值。对于表外数字，可在**发生故障的同一系统**运行 `python3 -c 'import errno,os,sys; n=int(sys.argv[1]); print(errno.errorcode.get(n),os.strerror(n))' 28`，将末尾的 28 换成现场数字。[Linux 基础错误码](https://github.com/torvalds/linux/blob/master/include/uapi/asm-generic/errno-base.h) · [Linux 扩展错误码](https://github.com/torvalds/linux/blob/master/include/uapi/asm-generic/errno.h) · [Apple Darwin 错误码](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/sys/errno.h)

| 系统错误 | Linux | macOS | 典型报错信息 | 触发场景与处理 |
| --- | ---: | ---: | --- | --- |
| `EIO` | 5 | 5 | `Input/output error` | 读日志、写 CSV 或刷新时，存储层报告 I/O 失败。记下时间、路径和失败阶段，检查该卷的系统或 NAS 存储日志。读失败时从健康副本恢复；写失败时换健康目标重新导出。单凭 5 无法定位到具体硬盘。 |
| `ENOSPC` | 28 | 28 | `No space left on device` | 输出卷或临时卷空间耗尽，创建文件时也可能是 inode 耗尽。对实际目标目录运行 `df -h <目录>`，支持时再用 `df -i <目录>` 检查 inode。释放空间或换卷后重新生成。 |
| `EDQUOT` | 122 | 69 | `Disk quota exceeded` / `Disc quota exceeded` | 卷有空闲空间，但账号、组、项目或共享目录达到配额。检查运行账号及目标目录的配额，调整额度或改用有额度的目标。 |
| `EROFS` | 30 | 30 | `Read-only file system` | 创建或写入输出失败。检查挂载状态，选可写目录。若卷意外变为只读，先检查存储告警。 |
| `EFBIG` | 27 | 27 | `File too large` | 单个输出触及文件系统或进程文件大小限制。查目标文件系统及 `ulimit -f`，换支持大文件的卷或按完整记录分批导出。进程也可能收到文件大小限制信号。 |
| `ENOENT` | 2 | 2 | `No such file or directory` | 输入不存在、链接目标失效或输出父目录缺失。核对绝对路径、日志轮转和挂载点；需要时先创建正确的输出目录。 |
| `ENOTDIR` | 20 | 20 | `Not a directory` | 路径中间一级是普通文件。逐级核对目录，例如路径写成了 `sqllog.txt/archive`。 |
| `EISDIR` | 21 | 21 | `Is a directory` | 把目录当日志读取，或将 stdout 重定向到目录本身。补全输入或输出文件名。 |
| `ENAMETOOLONG` | 36 | 63 | `File name too long` | 完整路径或其中一个名字过长。缩短层级和文件名，尤其检查自动拼接的文件名。 |
| `ELOOP` | 40 | 62 | `Too many levels of symbolic links` | 符号链接成环或层数过多。逐级查看链接目标，直接使用真实文件路径。 |
| `EACCES` | 13 | 13 | `Permission denied` | 用实际运行账号核对输入可读、各父目录可遍历，以及输出文件可写。创建新文件还要求目标目录允许创建。检查 ACL 和共享端授权。 |
| `EPERM` | 1 | 1 | `Operation not permitted` | 操作受到系统保护、文件标志或安全策略限制。macOS 上核对运行应用的目录访问授权，检查目标文件是否锁定，或换到已获授权的位置。 |
| `EMFILE` | 24 | 24 | `Too many open files` | 单个进程打开的文件过多。检查该进程的打开文件数及 `ulimit -n`，及时释放迭代器并降低并发。 |
| `ENFILE` | 23 | 23 | `Too many open files in system` | 系统级打开文件数达到上限。检查整机文件句柄占用，定位异常进程并释放句柄。 |
| `ESPIPE` | 29 | 29 | `Illegal seek` | 默认编码探测对管道等输入执行 seek。先把输入完整保存为普通文件，再将文件路径交给解析器。 |
| `EPIPE` | 32 | 32 | `Broken pipe` | 写 stdout 时下游已关闭，例如用 `head` 提前结束读取。若要完整 CSV，改写普通文件，或排除下游故障并让它读到结尾。 |
| `ENXIO` | 6 | 6 | `No such device or address` / `Device not configured` | 访问路径背后的设备不可用。核实外置盘、挂载卷或设备是否仍在线，恢复后确认挂载的是原卷。 |
| `ESTALE` | 116 | 70 | `Stale file handle` / `Stale NFS file handle` | 网络文件系统上的旧句柄失效。重新确认共享路径和源文件身份，打开新的迭代器，从稳定副本重读。 |
| `ETIMEDOUT` | 110 | 60 | `Connection timed out` / `Operation timed out` | 远程存储请求超时。检查共享服务、网络和服务端负载，恢复后先验证文件能完整读出。 |
| `ECONNRESET` | 104 | 54 | `Connection reset by peer` | 共享连接被对端重置。检查服务端是否重启、会话是否中断。重连后重新打开文件。 |
| `ENETUNREACH` | 101 | 51 | `Network is unreachable` | 访问共享存储时到目标网络无可用路由。检查客户端网络、VPN 和路由，再用同一账号访问共享路径。 |
| `EHOSTUNREACH` | 113 | 65 | `No route to host` | 到具体存储主机不可达。检查主机、地址和网关，确认共享恢复后再开始导出。 |

### Windows 常见系统码

Windows 上按 Win32 十进制码查，消息随系统语言变化。要取得该机器上的报错原文，在 PowerShell 中运行 `[ComponentModel.Win32Exception]::new(1117).Message`，将 1117 替换成现场数字。特别注意 `os error 5` 在 Windows 上表示拒绝访问。下表为系统定义，实际应用输出以本机 stderr 为准。[Microsoft 系统错误码 0–499](https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--0-499-) · [Microsoft 系统错误码 1000–1299](https://learn.microsoft.com/en-us/windows/win32/debug/system-error-codes--1000-1299-)

| Win32 码 | 系统消息标识 | 含义与处理 |
| ---: | --- | --- |
| 2 / 3 | `ERROR_FILE_NOT_FOUND` / `ERROR_PATH_NOT_FOUND` | 文件或目录路径不存在。核对盘符、UNC 共享路径、父目录和轮转后的文件名。 |
| 5 | `ERROR_ACCESS_DENIED` | 拒绝访问。检查运行账号的文件和共享权限，以及是否把目录作为输入文件。 |
| 32 | `ERROR_SHARING_VIOLATION` | 其他进程的打开方式限制共享访问。确认写入方完成轮转或释放句柄，从可读取的副本解析。 |
| 19 | `ERROR_WRITE_PROTECT` | 介质写保护。确认目标卷状态，换到可写目标后重新导出。 |
| 39 / 112 | `ERROR_HANDLE_DISK_FULL` / `ERROR_DISK_FULL` | 目标磁盘已满。检查输出或临时目录所在卷，释放空间或换卷。 |
| 23 / 1117 | `ERROR_CRC` / `ERROR_IO_DEVICE` | 数据校验失败或设备 I/O 故障。记录卷名和时间，查看系统事件日志，改用健康数据副本或输出卷。 |
| 53 / 64 | `ERROR_BAD_NETPATH` / `ERROR_NETNAME_DELETED` | 网络路径无法访问或共享连接中断。确认 UNC 路径和共享服务，恢复连接后重新打开文件。 |
| 109 | `ERROR_BROKEN_PIPE` | 输出管道已关闭。查看下游进程是否提前退出；需要完整结果时重新导出。 |

### 恢复后怎样确认导出完整

保留失败时的 stderr、退出码和输入、输出路径。从同一份稳定输入重新导出到**新文件**，防止覆盖上一份完整结果。确认 `batch_export` 自身退出码为 0，再用 CSV 解析器统计数据记录数，与该输入的成功解析条数核对。SQL 可包含换行，`wc -l` 会把多行字段重复计数。若在 shell 管道中导出，还要检查导出进程和下游各自的状态。

macOS 上已用本仓库的 `batch_export` 实测输入错误码 2、13、20、21、62、63 和输出管道错误码 32，七种情况的进程退出码均为 1。磁盘介质损坏、空间或配额耗尽等条目按代码调用位置和操作系统定义整理。

## 按行定位格式错误和漏读

`line_number` 从 1 起算，指向该记录的第一行。多行 SQL 的后续行归入同一条记录。`raw` 只包含首行，无法解码的字节可能显示为 `�`。例如报错在第 42 行时，可以查看其前后文。

```sh
sed -n '40,46p' "/path/to/sqllog.txt"
```

一条可识别的记录可以写作：

```text
2025-08-12 10:57:09.548 (EP[0] user:SYSDBA) [SEL] SELECT 1 EXECTIME: 1(ms) ROWCOUNT: 1(rows) EXEC_ID: 1.
```

若记录变少但没有报错，先直接遍历 `records`。记录起点按行首时间戳的固定位置识别，多余前缀或损坏的时间戳可能让一行并入上一条 SQL。当前源码对行首为 `20YY-MM-DD HH:MM:SS.mmm` 的候选行检查日期、时间和分隔符。引号或块注释中的时间戳可作为 SQL 续行。解析器会结合元数据、SQL 起始词及引号闭合情况判断下一条记录。丢弃超限正文后，带缩进的续行和括号内的普通文字仍可跳过。若原始 SQL 嵌入了完整日志，请结合原文件核对边界。

`skip_errors()`、`apply_filter()`、`filter_by_exec_time()` 和 `filter_by_sql_contains()` 都会丢弃迭代中的错误，包括 I/O 错误。需要过滤又要看到错误时使用 `apply_filter_keep_errors()`。

下面的函数统计成功条数和格式错误条数。它会继续处理下一条格式正确的记录，文件读取失败时则向调用方返回错误。

```rust
use dm_database_parser_sqllog::{records, ParseError};

fn inspect(path: &str) -> Result<(usize, usize), ParseError> {
    let (mut parsed, mut malformed) = (0, 0);
    for item in records(path)? {
        match item {
            Ok(_) => parsed += 1,
            Err(ParseError::InvalidFormat { line_number, .. }) => {
                malformed += 1;
                eprintln!("{path} 第 {line_number} 行格式异常");
            }
            Err(err) => return Err(err),
        }
    }
    Ok((parsed, malformed))
}
```

中文乱码或 SQL 中出现 `�` 时，先核实源文件编码，再通过 `LogParserBuilder::encoding_hint` 指定 `FileEncodingHint::Utf8` 或 `FileEncodingHint::Gb18030`。解码降级时可能仍返回成功。若只有执行耗时为零，检查原始 `EXECTIME` 和 `source_exectime`。后者为 `None` 表示没有可识别的原始耗时；显式的 `0(us)` 会保留数值和单位。

## 参数和运行环境引起的 panic

| 可见消息或位置 | 触发条件 | 如何解决 |
| --- | --- | --- |
| `ts_between: start (...) must be <= end (...)` | 构造时间范围时，起点字符串按字典序大于终点。 | 两端使用相同的定长时间格式，先校验起点小于或等于终点。 |
| `exec_time_between: min_ms (...) must be <= max_ms (...)` | 下限大于上限，或任一端为 `NaN`。 | 将两端都换算成毫秒，检查输入可比较且下限小于或等于上限。 |
| 在 `spawn_blocking` 处提示缺少 Tokio runtime | 在 Tokio 运行时外驱动 `AsyncLogParser::parse()`。任务尚未创建，调用处可直接 panic。 | 在 Tokio 运行时内 await，例如使用 `#[tokio::main(flavor = "current_thread")]`。若编译时报找不到 `AsyncLogParser`，先为本库启用 `async` feature；该宏还需要 Tokio 的 `rt` 和 `macros`。 |

## 示例程序的退出码

以下指直接运行已编译的示例。成功结束为 `0`。要单独取得示例进程的状态，可先编译，再运行并立即查看 `$?`。

```sh
cargo build --locked --example batch_export
./target/debug/examples/batch_export "/path/to/sqllog.txt" > records.csv
echo "$?"
```

| Return code | Description / 示例 | 如何解决 |
| --- | --- | --- |
| `1`（显式退出） | `batch_export`、`filter_builder`、`filter_slow_queries` 缺少文件参数，打印 `Usage: ... <path-to-sqllog>`。 | 在示例名后传入日志路径。通过 Cargo 运行可用 `cargo run --example batch_export -- "/path/to/sqllog.txt"`。 |
| 失败（本机示例返回 `1`） | 示例的运行函数返回 `Err`。三者均可能打开输入失败。`batch_export` 还会因坏记录、读取失败，或标准输出写入、刷新失败而中止。 | 依据 stderr 判断输入或输出故障。输入按上表修复；写入失败检查目标空间和下游管道是否提前关闭。非零退出时 CSV 可能只有表头或部分数据，修复后重新生成。 |
| `0` 但记录数偏少 | 两个过滤示例会跳过格式错误项，遇到 I/O 错误会返回失败，并且仅输出满足条件的记录。 | 用上面的 `inspect` 先核对完整输入，再核对耗时阈值和 SQL 过滤条件。 |

## 仓库维护脚本和发布检查

| Return code | Description / 可见消息 | 如何解决 |
| --- | --- | --- |
| `1` | `ERROR: baseline file not found: benchmarks/baseline.json` | 从仓库根目录运行，确认当前检出包含该基线文件。 |
| `1` | `FAIL: <bench_key>`，后接 baseline、current、regression。平均耗时增幅按一位小数计算后超过 5%。 | 在可比环境运行 `cargo bench --bench parser_benchmark`，再运行 `bash scripts/check-regression.sh`。按失败的 benchmark 名称核对结果与基线。 |
| 警告，单项跳过 | `WARNING: estimates file not found: ... (skipping)` 或 `WARNING: could not read values for ... (null), skipping`。其余项未触发失败时可返回 `0`。 | 核对基线键名、对应的 `target/criterion/<bench_key>/new/estimates.json` 和其中的 `mean.point_estimate`。确认该项实际输出 `PASS` 或 `FAIL`。 |
| 子命令失败状态 | `scripts/pre-push` 先跑基准再检查回归。基准中 `tmpfile`、`write`、`flush` 或打开测试文件可能 panic。 | 单独运行失败的步骤。核对临时目录空间、读写权限，以及回归脚本需要的 `jq` 和 `awk`。 |
| `1` | 发布步骤显示 `Error: Invalid version format: ...` 或 `Error: tag version (...) != Cargo.toml version (...)`。 | 检查发布标签形如 `v3.0.0-dev.2`，去掉 `v` 后须与该提交的 `Cargo.toml` 包版本逐字一致。 |

错误定义和调用位置见仓库中的 `src/error.rs`、`src/parser/`、`src/filter/`、`src/async_api/mod.rs`。终端输出由 `examples/`、`scripts/` 和 `.github/workflows/release.yml` 定义。
