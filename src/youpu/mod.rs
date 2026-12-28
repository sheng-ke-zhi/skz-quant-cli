//! 有谱 Open 评测。只把当前题训练数据交给模型，所有请求都由 SKZ 客户端发送。
mod agent;
mod analysis;
mod market;
mod query;
use crate::{Error, client::Client};
pub use agent::{RunOptions, run};
use analysis::Analysis;
pub use market::market_view;
pub use query::{Query, table_csv};
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Error>;

pub fn validate_id(id: &str) -> Result<()> {
    if id.len() != 36
        || !id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
    {
        return Err(Error::Args("ID 必须为轮次 UUID".into()));
    }
    Ok(())
}

fn invalid() -> Error {
    Error::Internal("有谱响应缺少所需字段或数据未对齐，请检查服务版本".into())
}

fn stale() -> Error {
    Error::Api {
        status: 409,
        code: "YOUPU_STALE".into(),
        title: "轮次或题目已变化，请先用 skz youpu current 确认进度，勿重交旧答案".into(),
        retry_after_ms: None,
    }
}

pub fn field<'a>(obj: &'a Value, name: &str) -> Result<&'a str> {
    obj[name]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(invalid)
}

pub fn finished(round: &Value) -> bool {
    round["finished"].as_i64().is_some_and(|n| n > 0) || round["finished"] == true
}

pub fn check_question(data: &Value, id: &str, index: u8, strategy: Option<&str>) -> Result<()> {
    if finished(data)
        || data["id"] != id
        || data["index"] != index
        || strategy.is_some_and(|s| data["strategy"] != s && data["question"]["strategy"] != s)
    {
        return Err(stale());
    }
    Ok(())
}

pub fn answer_body(id: &str, index: u8, mut answer: Value) -> Result<Value> {
    validate_id(id)?;
    if index <= 9 && answer == json!({"skipped":true}) {
        return Ok(json!({"id":id,"index":index,"skipped":true}));
    }
    if index > 9
        || !answer.as_object().is_some_and(|obj| {
            obj.keys()
                .all(|k| matches!(k.as_str(), "positive" | "reason" | "notes"))
        })
        || !answer["positive"].is_boolean()
    {
        return Err(Error::Args(
            "请单独提交 skipped=true，或提交布尔值 positive、reason 和可选 notes，轮次和题号由 CLI 绑定".into(),
        ));
    }
    if !answer["reason"].as_str().is_some_and(|s| {
        s.trim().encode_utf16().count() <= 2000
            && s.chars().filter(|c| !c.is_whitespace()).count() >= 10
    }) {
        return Err(Error::Args(
            "判断依据至少 10 个非空白字符，最多 2000 字".into(),
        ));
    }
    if let Some(notes) = answer.get("notes")
        && !notes.as_object().is_some_and(|obj| {
            obj.values()
                .all(|v| v.as_str().is_some_and(|s| s.encode_utf16().count() <= 500))
        })
    {
        return Err(Error::Args(
            "notes 应为因子名到点评的映射，每条最多 500 字".into(),
        ));
    }
    answer["id"] = json!(id);
    answer["index"] = json!(index);
    if answer.to_string().len() > 65536 {
        return Err(Error::Args("答案超过 64 KiB".into()));
    }
    Ok(answer)
}

pub fn analysis_view(mut data: Value, id: &str, index: u8, tail: Option<usize>) -> Result<Value> {
    check_question(&data, id, index, None)?;
    if let Some(n) = tail
        && let Some(rows) = data["rows"].as_array_mut()
    {
        rows.drain(..rows.len().saturating_sub(n));
    }
    Ok(data)
}

fn bank_for<'a>(home: &'a Value, code: &str) -> Result<&'a Value> {
    home["banks"]
        .as_array()
        .ok_or_else(invalid)?
        .iter()
        .find(|b| b["code"] == code)
        .ok_or_else(|| Error::Args("请从 skz youpu home 选择有效题库".into()))
}

pub struct Evidence {
    id: String,
    index: u8,
    code: String,
    strategy: String,
    data: Analysis,
    bank: Value,
    round: Value,
    rows: Value,
}

fn select(value: &Value, keys: &[&str]) -> Value {
    Value::Object(
        keys.iter()
            .filter_map(|k| value.get(*k).map(|v| (k.to_string(), v.clone())))
            .collect(),
    )
}

impl Evidence {
    pub fn load(api: &Client, round: &Value, home: &Value) -> Result<Self> {
        let id = field(round, "id")?;
        validate_id(id)?;
        let index = round["index"]
            .as_u64()
            .filter(|&i| i < 10)
            .ok_or_else(invalid)? as u8;
        let code = field(round, "code")?;
        let strategy = field(&round["question"], "strategy")?;
        let bank = bank_for(home, code)?;
        let attr = api.youpu_analysis()?;
        check_question(&attr, id, index, Some(strategy))?;
        let data = Analysis::new(&round["question"]["daily"], &attr["rows"])?;
        Ok(Self {
            id: id.into(),
            index,
            code: code.into(),
            strategy: strategy.into(),
            data,
            bank: select(
                bank,
                &[
                    "name",
                    "description",
                    "freq",
                    "symbols",
                    "train",
                    "validation",
                    "segments",
                    "definitions",
                    "dataset",
                ],
            ),
            round: round.clone(),
            rows: attr["rows"].clone(),
        })
    }

    pub fn input(&self, full: bool) -> Value {
        let mut input = select(
            &self.round,
            &["id", "index", "code", "started", "now", "deadline"],
        );
        let question = "根据策略表现判断是否有正收益预期";
        input["task"] = json!({
            "question":question,
            "rules":["每轮随机抽取 10 个策略，整轮共用 60 分钟，离开后继续计时。",question,"判断依据至少 10 字，不计空白。提交后不可修改。","不感兴趣可单独返回 skipped=true，跳过、超时不计分。胜率项、盈亏比项各 30 分，平衡准确率、收益分离度各 20 分。打平不算赢，经济项中性。"],
            "skip":{"skipped":true},
            "answer":{"positive":{"true":"正收益","false":"零或负收益"},"reason":"至少 10 个非空白字符，最多 2000 字","notes":"可选，键为本题 factor_name，点评最多 500 字"}
        });
        input["bank"] = self.bank.clone();
        input["question"] = select(
            &self.round["question"],
            &[
                "strategy",
                "metrics",
                "model",
                "processing",
                "route",
                "routeDetail",
                "weightType",
                "factors",
            ],
        );
        input["summary"] = self.data.summary();
        if full {
            input["question"]["daily"] = self.round["question"]["daily"].clone();
            input["attribution"] = self.rows.clone();
            input["normalized"] = self.data.normalized();
        }
        input
    }

    fn market(&self, api: &Client, symbol: &str, tail: Option<usize>) -> Result<Value> {
        if !self.bank["symbols"]
            .as_array()
            .is_some_and(|s| s.iter().any(|v| v == symbol))
        {
            return Err(Error::Args("请从 bank.symbols 选择行情品种".into()));
        }
        let raw = api.youpu_market(&self.code, &self.id, self.index, symbol)?;
        let mut result = market_view(raw, symbol, tail, &self.id, self.index)?;
        if let Some(obj) = result.as_object_mut() {
            obj.remove("id");
            obj.remove("index");
        }
        Ok(result)
    }
}
