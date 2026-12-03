//! 错误类型定义
//!
//! 定义了解析过程中可能出现的所有错误类型。
//!
//! # 用法说明
//!
//! ParseError 仅作为库 API 的错误返回类型，普通用户无需手动构造。

use thiserror::Error;

/// 解析错误类型
///
/// 包含了 SQL 日志解析过程中可能遇到的所有错误情况。
/// 记录错误提供起始行号，I/O 错误提供操作诊断。
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ParseError {
    /// 通用的格式错误
    #[error("invalid format at line {line_number} | raw: {raw}")]
    InvalidFormat {
        /// 原始输入数据
        raw: String,
        /// 文件行号
        line_number: u64,
    },

    /// 单条原始记录超过调用方指定的字节上限。
    #[error("record at line {line_number} exceeds the limit of {max_bytes} bytes")]
    RecordTooLarge {
        /// 记录起始行号（从 1 起算）
        line_number: u64,
        /// 配置的单条记录字节上限
        max_bytes: usize,
    },

    /// 文件未找到或无法访问
    #[error("file not found or inaccessible: {path}")]
    FileNotFound {
        /// 文件路径
        path: String,
    },

    /// IO 操作错误
    #[error("IO error: {0}")]
    IoError(String),
}

/// 失败的 I/O 操作。每种操作对应一个跨平台的项目错误码。
#[derive(Clone, Copy, Debug)]
pub enum IoOperation {
    /// 打开输入日志。
    Open,
    /// 读取输入日志或编码样本。
    Read,
    /// 在输入日志中定位。
    Seek,
    /// 创建或写入输出。
    Write,
    /// 刷新缓冲输出。
    Flush,
}

impl IoOperation {
    /// 在失败处记一条 ERROR 日志，并返回包含同一诊断的错误。
    pub fn report(self, target: &std::path::Path, source: std::io::Error) -> ParseError {
        use std::io::ErrorKind;

        let (code, description, default_action) = match self {
            Self::Open => ("SQLLOG-IO-001", "打开输入失败", "检查输入路径及挂载状态"),
            Self::Read => (
                "SQLLOG-IO-002",
                "读取输入失败",
                "检查输入卷，从可读的完整副本重试",
            ),
            Self::Seek => (
                "SQLLOG-IO-003",
                "输入定位失败",
                "将完整输入保存为可定位的普通文件再解析",
            ),
            Self::Write => (
                "SQLLOG-IO-004",
                "写入输出失败",
                "检查输出卷或下游进程后重新生成",
            ),
            Self::Flush => (
                "SQLLOG-IO-005",
                "刷新输出失败",
                "检查输出卷或下游进程后重新生成",
            ),
        };
        let action = match source.kind() {
            ErrorKind::NotFound => "检查路径、父目录和挂载点是否存在",
            ErrorKind::PermissionDenied => "检查运行账号的文件、目录和共享访问权限",
            ErrorKind::StorageFull => "释放目标卷空间或改用有空间的目录",
            ErrorKind::QuotaExceeded => "检查运行账号和目标目录的存储配额",
            ErrorKind::ReadOnlyFilesystem => "改用可写的目标目录",
            ErrorKind::BrokenPipe => "检查下游是否提前退出，需要完整输出时重新导出",
            ErrorKind::IsADirectory | ErrorKind::NotADirectory => "核对路径中的目录和文件名",
            _ => default_action,
        };
        let diagnostic = ParseError::IoError(format!(
            "[{code}] {description} target={target:?}；{source}；{action}"
        ));
        log::error!(target: "dm_database_parser_sqllog::io", "{diagnostic}");
        diagnostic
    }
}
