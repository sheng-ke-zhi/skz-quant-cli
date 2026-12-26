//! 与有谱网页相同的单利、252 日波动率、区间回撤和分项归因口径。
use super::{Result, invalid, query::cutoff};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) struct Analysis {
    pub dates: Vec<String>,
    pub legs: Vec<(&'static str, Vec<f64>)>,
    pub scaled: Vec<(&'static str, Vec<f64>)>,
    pub products: Vec<(String, Vec<Option<f64>>)>,
}

pub(super) struct Drawdown {
    pub peak: usize,
    pub low: usize,
    pub depth: f64,
    pub recovered: Option<usize>,
}

impl Drawdown {
    pub fn gap(&self, n: usize) -> usize {
        self.recovered.unwrap_or(n) - self.peak - 1
    }
    pub fn data(&self, dates: &[String]) -> Value {
        json!({"peak":dates[self.peak],"low":dates[self.low],"depth":self.depth,
               "recovered":self.recovered.map(|i|&dates[i]),"declineDays":self.low-self.peak,
               "recoveryDays":self.recovered.map(|i|i-self.low),"gap":self.gap(dates.len())})
    }
}

pub(super) fn underwater(daily: &[f64]) -> (Vec<f64>, Vec<Drawdown>) {
    let (mut high, mut total, mut peak) = (0., 0., 0);
    let mut periods: Vec<Drawdown> = Vec::new();
    let mut curve = Vec::with_capacity(daily.len());
    for (i, r) in daily.iter().enumerate() {
        total += r;
        let depth = high - total;
        if depth <= 1e-12 {
            if let Some(p) = periods.last_mut()
                && p.recovered.is_none()
            {
                p.recovered = Some(i)
            }
            peak = i;
            high = total;
            curve.push(0.);
        } else {
            if let Some(p) = periods.last_mut()
                && p.recovered.is_none()
            {
                if depth > p.depth {
                    p.depth = depth;
                    p.low = i;
                }
            } else {
                periods.push(Drawdown {
                    peak,
                    low: i,
                    depth,
                    recovered: None,
                });
            }
            curve.push(-depth);
        }
    }
    periods.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    (curve, periods)
}

fn volatility(series: &[f64]) -> Option<f64> {
    if series.len() < 2 {
        return None;
    }
    let n = series.len() as f64;
    let mean = series.iter().sum::<f64>() / n;
    Some((series.iter().map(|v| (v - mean).powi(2)).sum::<f64>() * 252. / (n - 1.)).sqrt())
}

pub(super) const METRICS: [&str; 11] = [
    "绝对收益",
    "年化收益",
    "最大回撤",
    "年化波动率",
    "下行波动率",
    "夏普比率",
    "卡玛比率",
    "日胜率",
    "日盈亏比",
    "新高占比",
    "新高间隔",
];

pub(super) fn summarize(series: &[f64]) -> Value {
    let n = series.len() as f64;
    let total = series.iter().sum::<f64>();
    let annual = total * 252. / n;
    let vol = volatility(series);
    let (curve, periods) = underwater(series);
    let max = periods.first().map_or(0., |p| p.depth);
    let gains: Vec<_> = series.iter().copied().filter(|v| *v > 0.).collect();
    let losses: Vec<_> = series.iter().copied().filter(|v| *v < 0.).collect();
    let pl = (!gains.is_empty() && !losses.is_empty()).then(|| {
        -(gains.iter().sum::<f64>() / gains.len() as f64)
            / (losses.iter().sum::<f64>() / losses.len() as f64)
    });
    json!({"绝对收益":total,"年化收益":annual,"最大回撤":max,"年化波动率":vol,"下行波动率":volatility(&losses),
        "夏普比率":vol.filter(|v|*v!=0.).map(|v|annual/v),"卡玛比率":(max!=0.).then(||annual/max),
        "日胜率":1.-losses.len() as f64/n,"日盈亏比":pl,"新高占比":curve.iter().filter(|v|**v==0.).count() as f64/n,
        "新高间隔":periods.iter().map(|p|p.gap(series.len())).max().unwrap_or(0)})
}

fn line_total(values: &[Option<f64>]) -> f64 {
    values.iter().flatten().sum()
}

impl Analysis {
    pub fn new(daily: &Value, rows: &Value) -> Result<Self> {
        let items = daily
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or_else(invalid)?;
        let mut dates = Vec::new();
        let mut returns = Vec::new();
        for item in items {
            let day = item[0].as_str().ok_or_else(invalid)?;
            if !super::query::valid_date(day) {
                return Err(invalid());
            }
            dates.push(day.to_owned());
            returns.push(item[1].as_f64().ok_or_else(invalid)?);
        }
        let mut legs = vec![("多空", returns)];
        let mut products = Vec::new();
        // 缺失或未对齐时只用发布的组合收益，避免把不同日期的分项拼起来。
        if let Some(rows) = rows.as_array()
            && rows.len() == dates.len()
            && rows.iter().zip(&dates).all(|(row, d)| row[0] == *d)
        {
            for (i, name) in ["多头", "空头", "基准"].into_iter().enumerate() {
                legs.push((
                    name,
                    rows.iter()
                        .map(|r| r[i + 1].as_f64().ok_or_else(invalid))
                        .collect::<Result<_>>()?,
                ));
            }
            legs.push((
                "超额",
                legs[0]
                    .1
                    .iter()
                    .zip(&legs[3].1)
                    .map(|(r, b)| r - b)
                    .collect(),
            ));
            let mut data = BTreeMap::new();
            for (i, row) in rows.iter().enumerate() {
                if let Some(breakdown) = row[4].as_object() {
                    for (name, value) in breakdown {
                        data.entry(name.clone())
                            .or_insert_with(|| vec![None; rows.len()])[i] = value.as_f64();
                    }
                }
            }
            products.extend(data);
            products.sort_by(|a, b| line_total(&b.1).total_cmp(&line_total(&a.1)));
        }
        let mut scaled: Vec<(&str, Vec<f64>)> = Vec::new();
        for (name, values) in legs.iter().take(4) {
            if let Some(vol) = volatility(values).filter(|v| *v >= 1e-12) {
                scaled.push((name, values.iter().map(|v| v * (0.2 / vol)).collect()));
            }
        }
        for (name, excess, sign) in [("多头", "多头超额", -1.), ("空头", "空头超额", 1.)]
        {
            if let Some((_, leg)) = scaled.iter().find(|s| s.0 == name)
                && let Some((_, bench)) = scaled.iter().find(|s| s.0 == "基准")
            {
                let values = leg.iter().zip(bench).map(|(r, b)| r + sign * b).collect();
                scaled.push((excess, values));
            }
        }
        Ok(Self {
            dates,
            legs,
            products,
            scaled,
        })
    }

    pub fn normalized(&self) -> Value {
        Value::Object(
            self.scaled
                .iter()
                .map(|(name, v)| (name.to_string(), json!(v)))
                .collect(),
        )
    }

    fn stability(&self, label: &str, start: usize, end: usize) -> Value {
        let stats = summarize(&self.legs[0].1[start..end]);
        let mut item = json!({"label":label,"days":end-start,"return":stats["绝对收益"],"drawdown":stats["最大回撤"],"sharpe":stats["夏普比率"],"winRate":stats["日胜率"]});
        if let Some((_, values)) = self.legs.get(4) {
            let alpha = summarize(&values[start..end]);
            item["excessReturn"] = alpha["绝对收益"].clone();
            item["excessDrawdown"] = alpha["最大回撤"].clone();
        }
        item
    }

    pub fn summary(&self) -> Value {
        let dates = &self.dates;
        let n = dates.len();
        let daily = &self.legs[0].1;
        let mut calendar = BTreeMap::<&str, f64>::new();
        let mut years = BTreeMap::new();
        for (i, (date, v)) in dates.iter().zip(daily).enumerate() {
            for k in [&date[..4], &date[..7]] {
                *calendar.entry(k).or_default() += v;
            }
            years.entry(&date[..4]).or_insert((i, i)).1 = i + 1;
        }
        let mut stability = vec![];
        for (months, label) in [(3, "近 3 个月"), (12, "近 1 年"), (0, "训练期")] {
            let start = if months == 0 {
                0
            } else {
                let first = cutoff(&dates[n - 1], months);
                dates.partition_point(|d| d < &first)
            };
            stability.push(self.stability(label, start, n));
        }
        for (year, (a, b)) in years.into_iter().rev() {
            stability.push(self.stability(year, a, b))
        }
        let drawdowns: Vec<_> = underwater(daily)
            .1
            .iter()
            .take(10)
            .map(|p| p.data(dates))
            .collect();
        let mut output = json!({"days":n,"from":dates[0],"to":dates[n-1],"comparison":{},"calendar":calendar,
            "stability":stability,"drawdowns":drawdowns,"contributions":{},"profitableDayRatio":{}});
        for (name, v) in &self.legs {
            output["comparison"][*name] = summarize(v)
        }
        for (name, v) in &self.products {
            let count = v.iter().flatten().count();
            output["contributions"][name] = json!(line_total(v));
            output["profitableDayRatio"][name] = json!(
                (count > 0)
                    .then(|| v.iter().flatten().filter(|v| **v > 0.).count() as f64 / count as f64)
            );
        }
        if self.products.is_empty() {
            output["warning"] = json!("分项数据缺失或交易日不匹配")
        }
        output
    }
}
