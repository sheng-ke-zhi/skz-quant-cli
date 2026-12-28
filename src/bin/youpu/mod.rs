use super::{emit_value, make_client, read_stdin_json, require_nonempty};
use clap::{Args, Subcommand};
use serde_json::{Value, json};
use skz::{Error, client::Client, config::Config, youpu::*};
use std::io::{IsTerminal, Write};

#[derive(Args)]
pub struct Format {
    /// 增加每日收益、归因和归一化序列
    #[arg(long, conflicts_with = "raw")]
    full: bool,
    /// 仅返回原始响应，不额外请求题库和归因
    #[arg(long)]
    raw: bool,
}

#[derive(Args)]
pub struct Question {
    /// 轮次 UUID，取自实际阅读的题面
    #[arg(value_parser = parse_id)]
    id: String,
    /// 题号，从 0 开始
    #[arg(value_parser = clap::value_parser!(u8).range(0..=9))]
    index: u8,
}

fn parse_id(s: &str) -> Result<String, String> {
    validate_id(s).map_err(|e| e.to_string())?;
    Ok(s.to_ascii_lowercase())
}

#[derive(Subcommand)]
pub enum YoupuCmd {
    /// 匿名检查网关与评测服务
    Health,
    /// 查看评测身份和题库
    Home,
    /// 确认当前 SKZ 身份对应的模型账号
    Whoami,
    /// 查看当前题目，无未完成轮次返回 null
    Current {
        #[command(flatten)]
        format: Format,
    },
    /// 开始计时或恢复唯一未完成轮次
    Start {
        code: String,
        #[command(flatten)]
        format: Format,
    },
    /// 提交本题判断，提交后不可修改。可从 stdin 读取一份 JSON
    Answer {
        #[command(flatten)]
        question: Question,
        #[arg(long, conflicts_with_all=["positive","reason","notes"])]
        stdin: bool,
        /// 不感兴趣，跳过本题；不提交方向或理由
        #[arg(long, conflicts_with_all=["positive","reason","notes","stdin"])]
        skip: bool,
        #[arg(long, required_unless_present_any=["stdin","skip"],action=clap::ArgAction::Set)]
        positive: Option<bool>,
        #[arg(long, required_unless_present_any = ["stdin", "skip"])]
        reason: Option<String>,
        /// 因子名到点评的 JSON 对象
        #[arg(long)]
        notes: Option<String>,
        #[command(flatten)]
        format: Format,
    },
    /// 当前题的多空、基准与品种贡献
    Analysis {
        #[command(flatten)]
        question: Question,
        #[arg(long)]
        tail: Option<std::num::NonZeroUsize>,
    },
    /// 训练期 K 线、品种收益、均线与 MACD
    Market {
        #[command(flatten)]
        question: Question,
        symbol: String,
        #[arg(long)]
        tail: Option<std::num::NonZeroUsize>,
    },
    /// 按日期查询训练期图表，默认 JSON
    Query {
        #[command(flatten)]
        question: Question,
        #[command(flatten)]
        query: Query,
        /// 输出带表头的 CSV
        #[arg(long)]
        csv: bool,
    },
    /// 列出已完赛的轮次
    History,
    /// 查看完赛报告
    Report {
        #[arg(value_parser = parse_id)]
        id: String,
    },
    /// 回看原题，或用 --analysis / --symbol 查看当题归因或行情
    Review {
        #[command(flatten)]
        question: Question,
        #[arg(long, conflicts_with = "symbol")]
        analysis: bool,
        #[arg(long)]
        symbol: Option<String>,
        #[arg(long)]
        tail: Option<std::num::NonZeroUsize>,
    },
    /// 查看同题横评资格（样本或独立块不足时不排名）
    Ranking,
    /// 自动评测。给出 CODE 会开考，省略时仅续答。-- 后传受信任的模型程序
    Run {
        code: Option<String>,
        #[arg(long)]
        full: bool,
        #[arg(long)]
        symbol: Vec<String>,
        #[arg(long, requires = "symbol")]
        tail: Option<std::num::NonZeroUsize>,
        #[arg(long, default_value_t = 8)]
        max_queries: u32,
        #[arg(last=true,required=true,num_args=1..,value_name="PROGRAM [ARGS...]")]
        command: Vec<String>,
    },
}

fn display(client: &Client, round: Value, fmt: Format, written: bool) -> Result<Value, Error> {
    if fmt.raw || round.is_null() || finished(&round) {
        return Ok(round);
    }
    let prepared = client
        .youpu_home()
        .and_then(|home| Evidence::load(client, &round, &home))
        .map(|e| e.input(fmt.full));
    // 开考/交卷后补充题面失败，保留已收到的写回执，不能让调用者重放写请求。
    match prepared {
        Err(_) if written => {
            let mut result = round;
            if let Some(obj) = result.as_object_mut() {
                obj.insert(
                    "warning".into(),
                    json!("写入成功，题面补充失败。请用 skz youpu current 查看，勿重新提交。"),
                );
            }
            Ok(result)
        }
        other => other,
    }
}

pub fn dispatch(action: YoupuCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    use YoupuCmd::*;
    let client = || make_client(identity);
    let output = match action {
        Health => Client::youpu_health(&Config::new()?)?,
        Home => client()?.youpu_home()?,
        Whoami => {
            let (api, name, source) = super::make_session(identity)?;
            let home = api.youpu_home()?;
            if home["user"]["kind"] != "model" || !home["user"]["name"].is_string() {
                return Err(Error::Api {
                    status: 401,
                    code: "YOUPU_IDENTITY".into(),
                    title: "未取得模型身份，请检查 SKZ 登录授权".into(),
                    retry_after_ms: None,
                });
            }
            json!({"kind":"model","name":home["user"]["name"],"source":source,"identity":name})
        }
        Current { format } => {
            let api = client()?;
            display(&api, api.youpu_current()?, format, false)?
        }
        Start { code, format } => {
            require_nonempty(&code, "code")?;
            let api = client()?;
            display(&api, api.youpu_start(&code)?, format, true)?
        }
        Answer {
            question: q,
            stdin,
            skip,
            positive,
            reason,
            notes,
            format,
        } => {
            let answer = if skip {
                json!({"skipped":true})
            } else if stdin {
                if std::io::stdin().is_terminal() {
                    return Err(Error::Args("请从管道传入答案 JSON".into()));
                }
                read_stdin_json()?
            } else {
                let mut value = json!({"positive":positive,"reason":reason});
                if let Some(raw) = notes {
                    value["notes"] = serde_json::from_str(&raw)
                        .map_err(|_| Error::Args("notes 需要 JSON 对象".into()))?;
                }
                value
            };
            let body = answer_body(&q.id, q.index, answer)?;
            let api = client()?;
            display(&api, api.youpu_answer(&body)?, format, true)?
        }
        Analysis { question: q, tail } => analysis_view(
            client()?.youpu_analysis()?,
            &q.id,
            q.index,
            tail.map(Into::into),
        )?,
        Market {
            question: q,
            symbol,
            tail,
        } => {
            require_nonempty(&symbol, "symbol")?;
            let api = client()?;
            let active = api.youpu_current()?;
            check_question(&active, &q.id, q.index, None)?;
            let raw = api.youpu_market(field(&active, "code")?, &q.id, q.index, &symbol)?;
            market_view(raw, &symbol, tail.map(Into::into), &q.id, q.index)?
        }
        Query {
            question: q,
            query,
            csv,
        } => {
            query.validate()?;
            let api = client()?;
            let active = api.youpu_current()?;
            check_question(&active, &q.id, q.index, None)?;
            let evidence = Evidence::load(&api, &active, &api.youpu_home()?)?;
            let mut table = evidence.query(&api, &query)?;
            if csv {
                let content = table_csv(&table)?;
                std::io::stdout()
                    .lock()
                    .write_all(content.as_bytes())
                    .map_err(|_| Error::Internal("CSV 输出失败".into()))?;
                return Ok(());
            }
            table["id"] = json!(q.id);
            table["index"] = json!(q.index);
            table["strategy"] = active["question"]["strategy"].clone();
            table
        }
        History => client()?.youpu_history()?,
        Ranking => client()?.youpu_ranking()?,
        Report { id } => client()?.youpu_report(&id, &[])?,
        Review {
            question: q,
            analysis,
            symbol,
            tail,
        } => {
            let mut query = vec![("question", q.index.to_string())];
            if let Some(s) = &symbol {
                require_nonempty(s, "symbol")?;
                query.push(("symbol", s.clone()));
            } else if analysis {
                query.push(("analysis", "1".into()))
            } else if tail.is_some() {
                return Err(Error::Args("--tail 仅用于归因或行情".into()));
            }
            let raw = client()?.youpu_report(&q.id, &query)?;
            if let Some(s) = symbol {
                market_view(raw, &s, tail.map(Into::into), &q.id, q.index)?
            } else if analysis {
                analysis_view(raw, &q.id, q.index, tail.map(Into::into))?
            } else {
                raw
            }
        }
        Run {
            code,
            full,
            symbol,
            tail,
            max_queries,
            command,
        } => {
            if let Some(c) = &code {
                require_nonempty(c, "code")?
            }
            require_nonempty(&command[0], "program")?;
            let (api, name, _) = super::make_session(identity)?;
            let options = RunOptions {
                code,
                full,
                symbols: symbol,
                tail: tail.map(Into::into),
                max_queries,
                command,
            };
            // 长轮次跨越 access token 有效期。固定身份名，后续请求沿用 SKZ 的加锁续期。
            run(api, || make_client(Some(&name)), options)?
        }
    };
    emit_value(&output, pretty);
    Ok(())
}
