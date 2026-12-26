use super::{Result, invalid};
use serde_json::{Value, json};

pub(super) const INDICATORS: [&str; 6] = ["MA5", "MA20", "MA60", "dif", "dea", "histogram"];

pub fn market_view(
    raw: Value,
    symbol: &str,
    tail: Option<usize>,
    id: &str,
    index: u8,
) -> Result<Value> {
    let bars = raw["bars"].as_array().ok_or_else(invalid)?;
    let profit = raw["profit"].as_array().ok_or_else(invalid)?;
    if raw["symbol"] != symbol || bars.is_empty() || bars.len() != profit.len() {
        return Err(invalid());
    }
    let close = bars
        .iter()
        .map(|bar| bar[2].as_f64().ok_or_else(invalid))
        .collect::<Result<Vec<_>>>()?;
    let start = bars.len().saturating_sub(tail.unwrap_or(bars.len()));
    // 与网页一致，指标在完整训练段预热，再按查询窗口切片。
    let mut indicators = json!({});
    for period in [5, 20, 60] {
        let mut sum = 0.;
        let mut series = Vec::new();
        for (i, c) in close.iter().enumerate() {
            sum += c - if i >= period { close[i - period] } else { 0. };
            if i >= start {
                series.push((i + 1 >= period).then_some(sum / period as f64))
            }
        }
        indicators[format!("MA{period}")] = json!(series);
    }
    let (mut fast, mut slow, mut signal) = (close[0], close[0], 0.);
    let (mut dif, mut dea, mut histogram) = (vec![], vec![], vec![]);
    for (i, c) in close.iter().enumerate() {
        fast += (c - fast) * 2. / 13.;
        slow += (c - slow) * 2. / 27.;
        let d = fast - slow;
        signal += (d - signal) * 2. / 10.;
        if i >= start {
            dif.push((i >= 25).then_some(d));
            dea.push((i >= 33).then_some(signal));
            histogram.push((i >= 33).then_some(2. * (d - signal)));
        }
    }
    indicators["dif"] = json!(dif);
    indicators["dea"] = json!(dea);
    indicators["histogram"] = json!(histogram);
    Ok(
        json!({"id":id,"index":index,"symbol":symbol,"total":bars.len(),"bars":&bars[start..],"profit":&profit[start..],"indicators":indicators}),
    )
}
