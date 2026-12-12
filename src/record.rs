/// EXECTIME 的原始数值。整数日志直接解析为 i64，以保留所有有效位。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DurationValue {
    Integer(i64),
    Fractional(f64),
}

impl std::fmt::Display for DurationValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Integer(value) => value.fmt(f),
            Self::Fractional(value) => value.fmt(f),
        }
    }
}

impl DurationValue {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        text.parse::<i64>().map(Self::Integer).ok().or_else(|| {
            text.parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(Self::Fractional)
        })
    }

    pub(crate) fn as_f64(self) -> f64 {
        match self {
            Self::Integer(value) => value as f64,
            Self::Fractional(value) => value,
        }
    }

    /// 在原始单位内四舍五入到整数，超出 i64 范围时取边界值。
    pub fn rounded(self) -> i64 {
        match self {
            Self::Integer(value) => value,
            Self::Fractional(value) => value.round() as i64,
        }
    }
}

/// 日志 EXECTIME 指标的数值与原始单位。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExecutionTime {
    Milliseconds(DurationValue),
    Microseconds(DurationValue),
}

impl ExecutionTime {
    pub(crate) fn milliseconds(self) -> f32 {
        let ms = match self {
            Self::Milliseconds(value) => value.as_f64(),
            Self::Microseconds(value) => value.as_f64() / 1000.0,
        };
        ms.clamp(f32::MIN as f64, f32::MAX as f64) as f32
    }

    /// 返回日志中的耗时数值及单位（`ms` 或 `us`）。
    pub fn into_parts(self) -> (DurationValue, &'static str) {
        match self {
            Self::Milliseconds(value) => (value, "ms"),
            Self::Microseconds(value) => (value, "us"),
        }
    }
}

/// SQL 日志记录
///
/// 表示一条完整的 SQL 日志记录，所有字段在解析时一次性填充。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sqllog {
    /// 时间戳，格式为 "YYYY-MM-DD HH:MM:SS.mmm"
    pub ts: String,

    /// 方括号标签（例如 `[SEL]`、`[ORA]`），若无则为 None
    pub tag: Option<String>,

    // ── 元数据字段 ──
    /// EP（Execution Point）编号，范围 0-255
    pub ep: u8,

    /// 会话 ID
    pub sess_id: String,

    /// 线程 ID
    pub thrd_id: String,

    /// 用户名
    pub username: String,

    /// 事务 ID
    pub trxid: String,

    /// 语句 ID
    pub statement: String,

    /// 应用程序名称
    pub appname: String,

    /// 客户端 IP 地址
    pub client_ip: String,

    // ── SQL 语句体 ──
    /// SQL 语句体
    pub sql: String,

    // ── 性能指标 ──
    /// 执行时间（毫秒）。缺失或单位未知时为 0.0，超出 f32 范围时取边界值。
    pub exectime: f32,

    /// 未统一单位的执行耗时。缺失、无效或未知单位时为 None。
    pub source_exectime: Option<ExecutionTime>,

    /// 影响的行数，缺失时为 0，正整数溢出时取 u32::MAX
    pub rowcount: u32,

    /// 执行 ID，缺失或超出 i64 范围时为 0
    pub exec_id: i64,
}
