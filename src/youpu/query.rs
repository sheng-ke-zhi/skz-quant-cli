use super::{
    Client, Error, Evidence, Result,
    analysis::{METRICS, summarize, underwater},
    invalid,
    market::INDICATORS,
};
use serde_json::{Value, json};
use std::ops::Range;

#[derive(clap::Args, serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[group(id = "YoupuQueryOptions")]
pub struct Query {
    #[arg(value_parser=["returns","compare","normalized","calendar","risk","attribution","products","market"])]
    pub view: String,
    /// 起止日期均包含边界，格式 YYYY-MM-DD
    #[arg(long)]
    pub from: Option<String>,
    #[arg(long)]
    pub to: Option<String>,
    /// 最近 3、12 或 36 个月
    #[arg(long)]
    pub months: Option<u32>,
    /// 区间末尾 N 个交易日或 N 根 K 线
    #[arg(long)]
    pub tail: Option<usize>,
    /// 仅 market 需要
    #[arg(long)]
    pub symbol: Option<String>,
}

fn month_days(y: u32, m: u32) -> u32 {
    match m {
        2 if y.is_multiple_of(400) || (y.is_multiple_of(4) && !y.is_multiple_of(100)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    }
}
pub(super) fn valid_date(s: &str) -> bool {
    if crate::chart::validate_date_flag(s).is_err() {
        return false;
    }
    let y = s[..4].parse().unwrap_or(0);
    let m = s[5..7].parse().unwrap_or(0);
    let d = s[8..].parse().unwrap_or(0);
    y > 0 && d > 0 && d <= month_days(y, m)
}

pub(super) fn cutoff(last: &str, months: u32) -> String {
    let y = last[..4].parse::<u32>().unwrap_or(0);
    let m = last[5..7].parse::<u32>().unwrap_or(1);
    let d = last[8..].parse::<u32>().unwrap_or(1);
    let ordinal = (y * 12 + m - 1).saturating_sub(months);
    let (y, m) = (ordinal / 12, ordinal % 12 + 1);
    format!("{y:04}-{m:02}-{:02}", d.min(month_days(y, m)))
}

impl Query {
    pub fn validate(&self) -> Result<()> {
        if !matches!(
            self.view.as_str(),
            "returns"
                | "compare"
                | "normalized"
                | "calendar"
                | "risk"
                | "attribution"
                | "products"
                | "market"
        ) {
            return Err(Error::Args("未知的查询视图".into()));
        }
        if (self.view == "market") != self.symbol.is_some()
            || self.symbol.as_ref().is_some_and(|s| s.trim().is_empty())
        {
            return Err(Error::Args("仅 market 查询需要指定 --symbol".into()));
        }
        if self.tail == Some(0) {
            return Err(Error::Args("tail 必须为正整数".into()));
        }
        if let Some(m) = self.months
            && (!matches!(m, 3 | 12 | 36) || self.from.is_some() || self.to.is_some())
        {
            return Err(Error::Args(
                "months 只能为 3、12、36，不能与 from、to 同用".into(),
            ));
        }
        if self.from.iter().chain(&self.to).any(|s| !valid_date(s))
            || matches!((&self.from,&self.to),(Some(a),Some(b)) if a>b)
        {
            return Err(Error::Args(
                "请传入有效的 YYYY-MM-DD 日期，起始日不能晚于结束日".into(),
            ));
        }
        Ok(())
    }

    fn window(&self, dates: &[String]) -> Result<Range<usize>> {
        let last = dates.last().ok_or_else(invalid)?;
        let from = self
            .months
            .map(|n| cutoff(last, n))
            .or_else(|| self.from.clone());
        let mut start = from.map_or(0, |d| dates.partition_point(|s| s < &d));
        let end = self
            .to
            .as_ref()
            .map_or(dates.len(), |d| dates.partition_point(|s| s <= d));
        if start >= end {
            return Err(Error::Args("所选区间没有本题训练数据".into()));
        }
        if let Some(n) = self.tail {
            start = start.max(end.saturating_sub(n))
        }
        Ok(start..end)
    }

    fn table(&self, dates: &[String], columns: Vec<&str>, rows: Vec<Value>) -> Value {
        let mut result = json!({"view":self.view,"from":dates.first(),"to":dates.last(),"observations":dates.len(),"columns":columns,"rows":rows});
        if let Some(symbol) = &self.symbol {
            result["symbol"] = json!(symbol)
        }
        result
    }
}

fn cumulative(iter: impl Iterator<Item = Option<f64>>) -> Vec<Value> {
    let mut total = 0.;
    iter.map(|v| {
        json!(v.map(|x| {
            total += x;
            total
        }))
    })
    .collect()
}

impl Evidence {
    pub fn query(&self, api: &Client, q: &Query) -> Result<Value> {
        q.validate()?;
        if let Some(symbol) = &q.symbol {
            let market = self.market(api, symbol, None)?;
            let bars = market["bars"].as_array().ok_or_else(invalid)?;
            let dates = bars
                .iter()
                .map(|bar| {
                    bar[0]
                        .as_str()
                        .and_then(|s| s.get(..10))
                        .filter(|s| valid_date(s))
                        .map(str::to_owned)
                        .ok_or_else(invalid)
                })
                .collect::<Result<Vec<_>>>()?;
            let range = q.window(&dates)?;
            let mut columns = vec!["时间", "开", "收", "低", "高", "成交量", "品种累计收益"];
            columns.extend(INDICATORS);
            let mut rows = vec![];
            for i in range.clone() {
                let mut row = bars[i].as_array().ok_or_else(invalid)?.clone();
                row.push(market["profit"][i].clone());
                row.extend(INDICATORS.map(|key| market["indicators"][key][i].clone()));
                rows.push(Value::Array(row));
            }
            return Ok(q.table(&dates[range], columns, rows));
        }
        let a = &self.data;
        let range = q.window(&a.dates)?;
        let dates = &a.dates[range.clone()];
        let daily = &a.legs[0].1[range.clone()];
        let mut columns = vec![];
        let mut rows = vec![];
        match q.view.as_str() {
            "compare" => {
                columns.push("方向");
                columns.extend(METRICS);
                for (name, v) in &a.legs {
                    let stats = summarize(&v[range.clone()]);
                    let mut row = vec![json!(name)];
                    row.extend(METRICS.map(|k| stats[k].clone()));
                    rows.push(Value::Array(row));
                }
            }
            "calendar" => {
                columns = vec!["月份", "收益", "盈利天数", "亏损天数", "持平天数"];
                let mut months = std::collections::BTreeMap::<&str, (f64, [usize; 3])>::new();
                for (date, v) in dates.iter().zip(daily) {
                    let (sum, counts) = months.entry(&date[..7]).or_default();
                    *sum += v;
                    counts[if *v > 0. {
                        0
                    } else if *v < 0. {
                        1
                    } else {
                        2
                    }] += 1;
                }
                for (month, (sum, [gain, loss, flat])) in months {
                    rows.push(json!([month, sum, gain, loss, flat]))
                }
            }
            "risk" => {
                columns = vec![
                    "前高日期",
                    "谷底日期",
                    "回撤幅度",
                    "修复日期",
                    "下跌天数",
                    "修复天数",
                    "新高间隔",
                ];
                for p in underwater(daily).1.into_iter().take(10) {
                    rows.push(json!([
                        dates[p.peak],
                        dates[p.low],
                        -p.depth,
                        p.recovered.map(|i| &dates[i]),
                        p.low - p.peak,
                        p.recovered.map(|i| i - p.low),
                        p.gap(dates.len())
                    ]));
                }
            }
            _ => {
                let mut series: Vec<(&str, Vec<Value>)> = vec![];
                let curve = |v: &[f64]| cumulative(v.iter().copied().map(Some));
                let values = |v: &[f64]| v.iter().map(|n| json!(n)).collect::<Vec<_>>();
                match q.view.as_str() {
                    "returns" => {
                        series.extend([
                            ("日收益", values(daily)),
                            ("累计收益", curve(daily)),
                            ("回撤", values(&underwater(daily).0)),
                        ]);
                        for (label, (_, v)) in ["多头累计", "空头累计"]
                            .into_iter()
                            .zip(a.legs.iter().skip(1))
                        {
                            series.push((label, curve(&v[range.clone()])))
                        }
                    }
                    "normalized" => {
                        for (name, v) in &a.scaled {
                            series.push((name, curve(&v[range.clone()])))
                        }
                    }
                    _ => {
                        if a.products.is_empty() {
                            return Err(Error::Args("本题归因缺失或交易日未对齐".into()));
                        }
                        if q.view == "attribution" {
                            for (name, v) in &a.legs {
                                series.push((name, values(&v[range.clone()])))
                            }
                        }
                        for (name, v) in &a.products {
                            let seq = v[range.clone()].iter().copied();
                            series.push((
                                name,
                                if q.view == "products" {
                                    cumulative(seq)
                                } else {
                                    seq.map(|v| json!(v)).collect()
                                },
                            ))
                        }
                    }
                }
                if series.is_empty() {
                    return Err(Error::Args("本题没有可用序列".into()));
                }
                columns.push("日期");
                columns.extend(series.iter().map(|s| s.0));
                for (i, d) in dates.iter().enumerate() {
                    let mut row = vec![json!(d)];
                    row.extend(series.iter().map(|s| s.1[i].clone()));
                    rows.push(Value::Array(row));
                }
            }
        }
        Ok(q.table(dates, columns, rows))
    }
}

pub fn table_csv(table: &Value) -> Result<String> {
    fn cell(v: &Value) -> String {
        match v {
            Value::Null => String::new(),
            Value::String(s) => {
                let prefix = if s.starts_with(['=', '+', '-', '@', '\t', '\r', '\n']) {
                    "'"
                } else {
                    ""
                };
                format!("\"{prefix}{}\"", s.replace('"', "\"\""))
            }
            _ => v.to_string(),
        }
    }
    let mut out = String::new();
    for row in
        std::iter::once(&table["columns"]).chain(table["rows"].as_array().ok_or_else(invalid)?)
    {
        out.push_str(
            &row.as_array()
                .ok_or_else(invalid)?
                .iter()
                .map(cell)
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push_str("\r\n");
    }
    Ok(out)
}
