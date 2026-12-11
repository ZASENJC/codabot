//! Excel P0 100 函数分派与支持名单（`docs/codaDocsExcelDesign.md` §3.3）。

pub mod date;
pub mod logic;
pub mod lookup;
pub mod math;
pub mod stat;
pub mod text;

use crate::{
    excel::grid::ExcelError,
    formula::{
        eval::{EvalContext, EvalValue},
        parser::Expr,
    },
};

/// 判断函数名（已大写、已去 `_xlfn.`/`_xlws.` 前缀）是否在 P0 支持集内。
pub fn isSupportedFunction(upperName: &str) -> bool {
    matches!(
        upperName,
        // 数学与三角（19 + 常用别名）
        "SUM"
            | "SUMIF"
            | "SUMIFS"
            | "SUMPRODUCT"
            | "ROUND"
            | "ROUNDUP"
            | "ROUNDDOWN"
            | "INT"
            | "ABS"
            | "MOD"
            | "POWER"
            | "SQRT"
            | "CEILING"
            | "CEILING.MATH"
            | "CEILING.PRECISE"
            | "FLOOR"
            | "FLOOR.MATH"
            | "FLOOR.PRECISE"
            | "MAX"
            | "MIN"
            | "RAND"
            | "RANDBETWEEN"
            | "SUBTOTAL"
            // 统计（16 + 常用别名）
            | "AVERAGE"
            | "AVERAGEIF"
            | "AVERAGEIFS"
            | "COUNT"
            | "COUNTA"
            | "COUNTBLANK"
            | "COUNTIF"
            | "COUNTIFS"
            | "MEDIAN"
            | "STDEV.S"
            | "STDEV"
            | "STDEV.P"
            | "STDEVP"
            | "VAR.S"
            | "VAR"
            | "VAR.P"
            | "VARP"
            | "RANK"
            | "RANK.EQ"
            | "LARGE"
            | "SMALL"
            | "PERCENTILE"
            | "PERCENTILE.INC"
            // 逻辑与信息（17）
            | "IF"
            | "IFS"
            | "IFERROR"
            | "IFNA"
            | "AND"
            | "OR"
            | "NOT"
            | "XOR"
            | "SWITCH"
            | "TRUE"
            | "FALSE"
            | "ISBLANK"
            | "ISERROR"
            | "ISNA"
            | "ISNUMBER"
            | "ISTEXT"
            | "ISFORMULA"
            // 查找与引用（14）
            | "VLOOKUP"
            | "HLOOKUP"
            | "XLOOKUP"
            | "INDEX"
            | "MATCH"
            | "XMATCH"
            | "OFFSET"
            | "INDIRECT"
            | "ROW"
            | "COLUMN"
            | "ROWS"
            | "COLUMNS"
            | "CHOOSE"
            | "HYPERLINK"
            // 文本（18）
            | "CONCAT"
            | "CONCATENATE"
            | "TEXTJOIN"
            | "LEFT"
            | "RIGHT"
            | "MID"
            | "LEN"
            | "FIND"
            | "SEARCH"
            | "REPLACE"
            | "SUBSTITUTE"
            | "TRIM"
            | "CLEAN"
            | "UPPER"
            | "LOWER"
            | "PROPER"
            | "TEXT"
            | "VALUE"
            // 日期与时间（16）
            | "TODAY"
            | "NOW"
            | "DATE"
            | "TIME"
            | "YEAR"
            | "MONTH"
            | "DAY"
            | "HOUR"
            | "MINUTE"
            | "SECOND"
            | "WEEKDAY"
            | "DATEDIF"
            | "EDATE"
            | "EOMONTH"
            | "NETWORKDAYS"
            | "WORKDAY"
    )
}

/// 联网函数名单：绝不发网络请求，按 `CDE-D5` / §3.2 保留缓存值并标记 `uncalculated`。
pub fn isNetworkFunction(upperName: &str) -> bool {
    matches!(
        upperName,
        "WEBSERVICE" | "STOCKHISTORY" | "RTD" | "FILTERXML"
    )
}

/// 执行函数求值；遇到联网函数或未实现函数时置 `ctx.hitUncalculated = true`。
pub fn evalFunction(name: &str, args: &[Expr], ctx: &EvalContext<'_>) -> EvalValue {
    let upper = name.to_ascii_uppercase();
    if isNetworkFunction(&upper) {
        ctx.hitUncalculated.set(true);
        return EvalValue::fromError(ExcelError::Name);
    }
    if let Some(res) = math::evalMath(&upper, args, ctx) {
        return res;
    }
    if let Some(res) = stat::evalStat(&upper, args, ctx) {
        return res;
    }
    if let Some(res) = logic::evalLogic(&upper, args, ctx) {
        return res;
    }
    if let Some(res) = lookup::evalLookup(&upper, args, ctx) {
        return res;
    }
    if let Some(res) = text::evalText(&upper, args, ctx) {
        return res;
    }
    if let Some(res) = date::evalDate(&upper, args, ctx) {
        return res;
    }
    ctx.hitUncalculated.set(true);
    EvalValue::fromError(ExcelError::Name)
}
