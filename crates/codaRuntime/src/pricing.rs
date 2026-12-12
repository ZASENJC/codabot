//! 文本账本和媒体报价共用的模型价格判定。
#![allow(non_snake_case)]
use serde_json::Value;

pub(crate) fn positiveNumber(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
}

pub fn hasModelPrice(pricing: Option<&Value>) -> bool {
    let Some(pricing) = pricing.and_then(Value::as_object) else {
        return false;
    };
    let isPerCall = pricing.get("quotaType").and_then(Value::as_i64) == Some(1);
    if isPerCall && let Some(usage) = pricing.get("usagePrices") {
        let Some(rates) = usage.as_array().filter(|a| !a.is_empty()) else {
            return false;
        };
        return rates.iter().all(|rate| {
            let fields = [
                rate.get("base"),
                rate.get("perSecond"),
                rate.get("perRequest"),
            ];
            fields.iter().any(|v| positiveNumber(*v).is_some())
                && fields
                    .iter()
                    .all(|v| v.is_none() || positiveNumber(*v).is_some())
        });
    }
    if isPerCall {
        return positiveNumber(pricing.get("callPrice")).is_some();
    }
    positiveNumber(pricing.get("tokenPrices").and_then(|t| t.get("input"))).is_some()
}
