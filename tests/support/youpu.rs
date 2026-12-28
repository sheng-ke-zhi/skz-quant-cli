use super::*;
use serde_json::{Value, json};
const ID: &str = "f4d30b10-55d6-440d-b053-e21201f52491";
const REASON: &str = "近期收益依赖单一品种且回撤未修复";

fn call(dir: &TempDir, s: &MockServer, args: &[&str]) -> Command {
    let mut cmd = skz(dir);
    cmd.env("SKZ_BASE_URL", s.url("/open/v1"))
        .env_remove("SKZ_READ_ONLY")
        .arg("youpu")
        .args(args);
    cmd
}
fn success(mut cmd: Command) -> Value {
    let output = cmd.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    json(&output.stdout)
}

fn fixtures(s: &MockServer) {
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/home")
            .header("authorization", "Bearer test");
        then.json_body(
            json!({"banks":[{"code":"P","symbols":["Q+1"]}],"user":{"kind":"model","name":"模型"}}),
        );
    });
    s.mock(|when,then|{
        when.method(GET).path("/open/v1/youpu/current").query_param("analysis","1");
        then.json_body(json!({"id":ID,"index":0,"strategy":"S","rows":[["2024-02-29",0.2,0,0.01,{"Q+1":0.2}],["2024-05-31",-0.1,0,0.01,{"Q+1":-0.1}]]}));
    });
    s.mock(|when,then|{
        when.method(GET).path("/open/v1/youpu/current").query_param_missing("analysis");
        then.json_body(json!({"id":ID,"index":0,"code":"P","deadline":361000,"now":1000,"score":30,"picks":["hidden"],"answers":[{}],
            "question":{"strategy":"S","review":"hidden","daily":[["2024-02-29",0.2],["2024-05-31",-0.1]]}}));
    });
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/market")
            .query_param("id", ID)
            .query_param("analysis", "1")
            .query_param("code", "P")
            .query_param("index", "0")
            .query_param("symbol", "Q+1");
        let bars: Vec<_> = (1..=70)
            .map(|i| json!(["2024-05-31 15:00", i, i, i, i, 10]))
            .collect();
        then.json_body(json!({"symbol":"Q+1","bars":bars,"profit":vec![0.1;70]}));
    });
}

#[test]
fn anonymous_health_and_all_help_pages() {
    let dir = TempDir::new().unwrap();
    let s = MockServer::start();
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/health")
            .header_missing("authorization");
        then.json_body(json!({"status":"ok"}));
    });
    assert_eq!(success(call(&dir, &s, &["health"]))["status"], "ok");
    for name in [
        "health", "whoami", "home", "current", "start", "answer", "analysis", "market", "query",
        "history", "report", "review", "ranking", "run",
    ] {
        call(&dir, &s, &[name, "--help"]).assert().success();
    }
}

#[test]
fn unified_oauth_uses_selected_identity_for_read_and_write() {
    let dir = config_with_token("existing-key");
    let s = MockServer::start();
    s.mock(|when, then| {
        when.method(POST)
            .path("/oauth/token")
            .body_includes("client_id=skz-cli");
        then.json_body(oauth_tokens("session-token", "refresh"));
    });
    let (child, url) = oauth_login_policy(&dir, &s, "--allow-write");
    let state = url.query_pairs().find(|p| p.0 == "state").unwrap().1;
    assert!(oauth_callback(&url, &format!("code=ok&state={state}")).starts_with("HTTP/1.1 303"));
    assert!(child.wait_with_output().unwrap().status.success());
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/home")
            .header("authorization", "Bearer session-token");
        then.json_body(json!({"user":{"kind":"model","name":"模型"}}));
    });
    let start = s.mock(|when, then| {
        when.method(POST)
            .path("/open/v1/youpu/rounds")
            .header("authorization", "Bearer session-token")
            .json_body(json!({"code":"P"}));
        then.json_body(json!({"id":ID,"index":0}));
    });
    assert_eq!(
        success(call(&dir, &s, &["whoami", "--id", "browser"]))["source"],
        "oauth"
    );
    assert_eq!(
        success(call(&dir, &s, &["start", "P", "--raw", "--id", "browser"]))["id"],
        ID
    );
    assert_eq!(
        json(&std::fs::read(creds_file(dir.path())).unwrap())["active"],
        "default"
    );
    start.assert_calls(1);
}

#[test]
fn training_evidence_all_views_and_csv() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    fixtures(&s);
    let get = |args: &[&str]| success(call(&dir, &s, args));
    let input = get(&["current", "--full"]);
    assert_eq!(input["summary"]["comparison"]["多空"]["绝对收益"], 0.1);
    assert_eq!(input["summary"]["profitableDayRatio"]["Q+1"], 0.5);
    assert_eq!(input["summary"]["drawdowns"][0]["depth"], 0.1);
    assert_eq!(input["summary"]["stability"][0]["days"], 2);
    assert!(!input.to_string().contains("hidden"));
    assert!(input.get("answers").is_none());
    assert_eq!(
        get(&["analysis", ID, "0", "--tail", "1"])["rows"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        get(&["market", ID, "0", "Q+1", "--tail", "1"])["indicators"]["MA60"][0],
        40.5
    );
    for view in [
        "compare",
        "returns",
        "normalized",
        "calendar",
        "attribution",
        "products",
        "risk",
    ] {
        let data = get(&["query", ID, "0", view, "--months", "3"]);
        assert_eq!(data["observations"], 2);
        assert_eq!(data["view"], view);
        assert_eq!(
            data["columns"].as_array().unwrap().len(),
            data["rows"][0].as_array().unwrap().len()
        );
    }
    assert_eq!(
        get(&["query", ID, "0", "returns", "--tail", "1"])["rows"][0],
        json!(["2024-05-31", -0.1, -0.1, -0.1, -0.1, 0.0])
    );
    let market = get(&["query", ID, "0", "market", "--symbol", "Q+1", "--tail", "1"]);
    assert_eq!(market["rows"][0][9], 40.5);
    call(&dir, &s, &["query", ID, "0", "risk", "--csv"])
        .assert()
        .success()
        .stdout(predicates::str::contains("前高日期"));
    call(&dir, &s, &["query", ID, "1", "risk"]).assert().code(7);
    call(&dir, &s, &["analysis", ID, "1"]).assert().code(7);
}

#[test]
fn history_review_ranking_and_inactive_current() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    for name in ["history", "ranking", "current"] {
        s.mock(|when, then| {
            when.path(format!("/open/v1/youpu/{name}"))
                .header("authorization", "Bearer test");
            then.body("null");
        });
        assert!(success(call(&dir, &s, &[name])).is_null());
    }
    s.mock(|when, then| {
        when.path(format!("/open/v1/youpu/history/{ID}"))
            .query_param("question", "3")
            .query_param("analysis", "1");
        then.json_body(json!({"id":ID,"index":3,"rows":[[1],[2]]}));
    });
    s.mock(|when, then| {
        when.path(format!("/open/v1/youpu/history/{ID}"))
            .query_param_missing("question");
        then.json_body(json!({"id":ID,"score":80}));
    });
    assert_eq!(success(call(&dir, &s, &["report", ID]))["score"], 80);
    assert_eq!(
        success(call(
            &dir,
            &s,
            &["review", ID, "3", "--analysis", "--tail", "1"]
        ))["rows"],
        json!([[2]])
    );
}

#[test]
fn validations_and_read_only_block_writes_before_request() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    let target = s.mock(|_, then| {
        then.status(500);
    });
    for args in [
        vec!["report", "../../wrong"],
        vec!["query", ID, "10", "risk"],
        vec!["query", ID, "1", "risk", "--from", "2023-02-29"],
        vec!["answer", ID, "0", "--stdin", "--positive", "true"],
        vec!["query", ID, "0", "market"],
        vec!["answer", ID, "0", "--positive", "false", "--reason", "短"],
        vec!["run", "P"],
    ] {
        call(&dir, &s, &args).assert().code(2);
    }
    for bad in [
        json!({"skipped":true,"positive":false}),
        json!({"skipped":true,"reason":REASON}),
        json!({"skipped":false}),
        json!({"positive":false,"reason":REASON,"index":1}),
        json!({"positive":true,"reason":REASON,"notes":{"f":"a".repeat(501)}}),
    ] {
        call(&dir, &s, &["answer", ID, "0", "--stdin"])
            .write_stdin(bad.to_string())
            .assert()
            .code(2);
    }
    skz(&dir)
        .args(["auth", "add", "reader", "--read-only"])
        .write_stdin("reader-key")
        .assert()
        .success();
    for args in [
        vec!["start", "P"],
        vec!["answer", ID, "0", "--positive", "false", "--reason", REASON],
        vec!["run", "P", "--", "never"],
    ] {
        call(&dir, &s, &args)
            .env("SKZ_READ_ONLY", "1")
            .assert()
            .code(8);
        skz(&dir)
            .env("SKZ_BASE_URL", s.url("/open/v1"))
            .args(["--id", "reader", "youpu"])
            .args(args)
            .assert()
            .code(8);
    }
    target.assert_calls(0);
}

#[test]
fn skip_is_exclusive_and_preserves_score_range() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    let post = s.mock(|when, then| {
        when.method(POST)
            .path("/open/v1/youpu/answers")
            .json_body(json!({"id":ID,"index":9,"skipped":true}));
        then.json_body(json!({"id":ID,"finished":1234,"scoring":{"total":null,"range":[70,100]}}));
    });
    call(
        &dir,
        &s,
        &["answer", ID, "9", "--skip", "--positive", "false"],
    )
    .assert()
    .code(2);
    let out = success(call(&dir, &s, &["answer", ID, "9", "--skip"]));
    assert_eq!(out["scoring"]["range"], json!([70, 100]));
    call(&dir, &s, &["answer", ID, "9", "--stdin"])
        .write_stdin(r#"{"skipped":true}"#)
        .assert()
        .success();
    post.assert_calls(2);
}

#[test]
fn answer_unknown_outcome_never_replays() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    let post = s.mock(|when, then| {
        when.method(POST)
            .path("/open/v1/youpu/answers")
            .json_body(json!({"id":ID,"index":2,"positive":false,"reason":REASON}));
        then.status(502);
    });
    let out = call(&dir, &s, &["answer", ID, "2", "--stdin"])
        .write_stdin(json!({"positive":false,"reason":REASON}).to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(
        json(&out.stderr)["error"]["remediation"]["verifyWith"],
        "skz youpu current"
    );
    post.assert_calls(1);
}

#[cfg(unix)]
#[test]
fn run_resumes_only_and_sends_training_evidence_then_one_answer() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    fixtures(&s);
    let post = s.mock(|when, then| {
        when.method(POST)
            .path("/open/v1/youpu/answers")
            .json_body(json!({"id":ID,"index":0,"positive":true,"reason":REASON}));
        then.json_body(json!({"id":ID,"finished":1234,"score":70}));
    });
    let script = r#"import json,os,sys
data=json.load(sys.stdin)
assert not any(k.startswith(('SKZ_', 'YOUPU_')) for k in os.environ)
assert 'hidden' not in str(data) and 'score' not in data and 'user' not in data
if data['research']['remaining']==1:
    print(json.dumps({'query':{'view':'risk'}}))
else:
    assert data['research']['exchanges'][0]['result']['rows'][0][2]==-0.1
    print(json.dumps({'positive':True,'reason':sys.argv[1]}))"#;
    let mut cmd = call(
        &dir,
        &s,
        &[
            "run",
            "--max-queries",
            "1",
            "--",
            "python3",
            "-c",
            script,
            REASON,
        ],
    );
    cmd.env("YOUPU_TOKEN", "ignored");
    assert_eq!(success(cmd)["score"], 70);
    post.assert_calls(1);
}

#[cfg(unix)]
#[test]
fn run_starts_once_and_binds_all_ten_answers_to_the_seen_questions() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    fn round(index: usize) -> Value {
        if index == 10 {
            return json!({"id": ID, "index": 10, "finished": 12345, "score": 90});
        }
        json!({
            "id":ID, "index":index, "code":"P", "deadline":361000, "now":1000,
            "question":{"strategy":format!("S{index}"),"daily":[["2024-02-29",0.2]]}
        })
    }
    let dir = config_with_token("test");
    let s = MockServer::start();
    s.mock(|when, then| {
        when.method(GET).path("/open/v1/youpu/home");
        then.json_body(json!({"banks":[{"code":"P","symbols":[]}]}));
    });
    let start = s.mock(|when, then| {
        when.method(POST)
            .path("/open/v1/youpu/rounds")
            .json_body(json!({"code":"P"}));
        then.json_body(round(0));
    });
    let analysis = s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/current")
            .query_param("analysis", "1");
        let count = AtomicUsize::new(0);
        then.respond_with(move |_| {
            let index = count.fetch_add(1, Ordering::SeqCst);
            let body = json!({"id":ID,"index":index,"strategy":format!("S{index}"),"rows":[]});
            ureq::http::Response::new(body.to_string()).into()
        });
    });
    let answers: Vec<_> = (0..10)
        .map(|index| {
            s.mock(|when, then| {
                let answer = json!({"id":ID,"index":index,"reason":REASON,"positive":index%2==0});
                when.method(POST)
                    .path("/open/v1/youpu/answers")
                    .json_body(answer);
                then.json_body(round(index + 1));
            })
        })
        .collect();
    let program = r#"import json,sys
q=json.load(sys.stdin)
assert q['question']['strategy']=='S'+str(q['index'])
assert 'research' not in q
print(json.dumps({'positive':q['index']%2==0,'reason':sys.argv[1]}))"#;
    let result = success(call(
        &dir,
        &s,
        &[
            "run",
            "P",
            "--max-queries",
            "0",
            "--",
            "python3",
            "-c",
            program,
            REASON,
        ],
    ));
    assert_eq!(result, round(10));
    start.assert_calls(1);
    analysis.assert_calls(10);
    for post in answers {
        post.assert_calls(1);
    }
}

#[test]
fn stale_analysis_does_not_wait_for_timeout_or_submit_an_answer() {
    let dir = config_with_token("test");
    let s = MockServer::start();
    s.mock(|when, then| {
        when.method(GET).path("/open/v1/youpu/home");
        then.json_body(json!({"banks":[{"code":"P","symbols":[]}]}));
    });
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/current")
            .query_param("analysis", "1");
        then.json_body(json!({"id":ID,"index":0,"strategy":"different","rows":[]}));
    });
    s.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/youpu/current")
            .query_param_missing("analysis");
        let active = json!({"id":ID,"index":0,"code":"P","deadline":361000,"now":1000,
                          "question":{"strategy":"S","daily":[["2024-02-29",0.2]]}});
        then.json_body(active);
    });
    let writes = s.mock(|when, then| {
        when.method(POST);
        then.status(500);
    });
    call(&dir, &s, &["run", "--", "never"])
        .timeout(std::time::Duration::from_secs(5))
        .assert()
        .code(7);
    writes.assert_calls(0);
}
