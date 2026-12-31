//! 端到端测试：spawn `skz`，用 httpmock 当平台，断言 stdout / stderr / exit code。
//! 网络全部通过 `SKZ_BASE_URL` 走本地 mock，不访问真实平台。

use assert_cmd::Command;
use httpmock::Method;
use httpmock::Mock;
use httpmock::prelude::*;
use tempfile::TempDir;

/// credentials 文件路径：与 `credentials::credentials_path()` 的解析逻辑一致。
/// Linux 测试把 XDG_CONFIG_HOME 直接指向 base（它本身就是「.config」那一层）
/// → `base/skz/credentials`；macOS 测试把 HOME 指向 base，代码手动拼 `.config`
/// → `base/.config/skz/credentials`。有了它测试才能在开发机（macOS）与 CI（Linux）都跑通。
fn creds_file(base: &std::path::Path) -> std::path::PathBuf {
    let dir = if cfg!(target_os = "macos") {
        base.join(".config").join("skz")
    } else {
        base.join("skz")
    };
    dir.join("credentials")
}

/// 建一个带 credentials 的临时配置目录（token 唯一来源）。
fn config_with_token(token: &str) -> TempDir {
    let dir = TempDir::new().unwrap();
    let creds = creds_file(dir.path());
    std::fs::create_dir_all(creds.parent().unwrap()).unwrap();
    std::fs::write(&creds, token).unwrap();
    dir
}

/// 一个隔离到临时配置目录的 `skz` 命令（XDG_CONFIG_HOME + HOME 都指向它）。
fn skz(dir: &TempDir) -> Command {
    let mut cmd = Command::cargo_bin("skz").unwrap();
    #[cfg(windows)]
    {
        assert!(
            cfg!(debug_assertions),
            "Windows 集成测试需要隔离配置的调试版 CLI"
        );
        cmd.env("SKZ_TEST_CONFIG_ROOT", dir.path());
    }
    cmd.env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .env_remove("DSH_HOME")
        .env(
            "SKZ_PLUGINS_DIR",
            env!("CARGO_MANIFEST_DIR").to_string() + "/plugins",
        );
    cmd
}

fn json(bytes: &[u8]) -> serde_json::Value {
    serde_json::from_slice(bytes).expect("output was not JSON")
}

#[test]
fn installer_location_command_is_hidden_and_local_only() {
    let dir = TempDir::new().unwrap();
    let out = skz(&dir).arg("--help").output().unwrap();
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("__workbuddy-desktop"));
    #[cfg(not(windows))]
    {
        let out = skz(&dir).arg("__workbuddy-desktop").output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(
            json(&out.stderr)["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Windows")
        );
    }
}

#[test]
fn update_download_flags_never_upgrade_other_channels() {
    let dir = TempDir::new().unwrap();
    for flag in ["--check", "--download"] {
        let out = skz(&dir).args(["update", flag]).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("Windows"));
    }
}

fn assert_cli_route(
    method: Method,
    path: &str,
    args: &[&str],
    stdin: &str,
    status: u16,
    response: &str,
) -> serde_json::Value {
    let server = MockServer::start();
    let route = server.mock(|when, then| {
        when.method(method).path(path);
        then.status(status).body(response);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(args)
        .write_stdin(stdin)
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    route.assert_calls(1);
    assert!(
        out.status.success(),
        "args={args:?} stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    json(&out.stdout)
}

fn mock_factor_routes<'a>(server: &'a MockServer, codes: &[&str]) -> Mock<'a> {
    let items: Vec<_> = codes
        .iter()
        .map(|code| {
            serde_json::json!({
                "code": code,
                "name": code,
                "compute_engine": "alpha158",
                "key_inspect": "x",
                "economic_logic": "x",
                "why_effective": "x",
                "market_mechanism": "x",
                "failure_scenarios": [],
                "description": "",
                "tags": [],
                "creator": null,
                "create_time": "2026-01-01T00:00:00Z"
            })
        })
        .collect();
    let body = serde_json::json!({
        "code": 0,
        "msg": "ok",
        "data": {"total": items.len(), "items": items}
    })
    .to_string();
    server.mock(move |when, then| {
        when.method(GET).path("/research/factor-routes");
        then.status(200).body(body);
    })
}

fn mock_problem<'a>(server: &'a MockServer, code: &str) -> Mock<'a> {
    let body = serde_json::json!({
        "code": 0,
        "msg": "ok",
        "data": {
            "code": code,
            "dataset": "stock",
            "description": "",
            "editable": true,
            "freq": "日线",
            "name": code,
            "source": "user",
            "symbols": ["000001.SZ"],
            "problem_type": "TimeSeriesProblem",
            "type_label": "时序",
            "time_segments": []
        }
    })
    .to_string();
    let path = format!("/research/problems/{code}");
    server.mock(move |when, then| {
        when.method(GET).path(path);
        then.status(200).body(body);
    })
}

fn mock_portfolios<'a>(server: &'a MockServer, codes: &[&str]) -> Mock<'a> {
    let items: Vec<_> = codes
        .iter()
        .map(|code| {
            serde_json::json!({
                "code": code,
                "status": "实盘",
                "base_market": "stock",
                "base_freq": "1d",
                "symbol_count": 1,
                "strategy_count": 1
            })
        })
        .collect();
    let body = serde_json::json!({"code": 0, "msg": "ok", "data": {"items": items}}).to_string();
    server.mock(move |when, then| {
        when.method(GET).path("/research/portfolios");
        then.status(200).body(body);
    })
}

fn mock_live_strategies<'a>(server: &'a MockServer, codes: &[&str]) -> Mock<'a> {
    let items: Vec<_> = codes
        .iter()
        .map(|code| {
            serde_json::json!({
                "base_freq": "1d",
                "code": code,
                "description": "",
                "last_heartbeat": null,
                "latest_weight_date": null,
                "outsample_sdt": null,
                "status": "实盘",
                "tags": [],
                "weight_type": "long_short"
            })
        })
        .collect();
    let body = serde_json::json!({
        "code": 0,
        "msg": "ok",
        "data": {
            "items": items,
            "page": 1,
            "page_size": 1000,
            "total": items.len(),
            "status_counts": {}
        }
    })
    .to_string();
    server.mock(move |when, then| {
        when.method(GET)
            .path("/research/strategies")
            .query_param("status", "实盘")
            .query_param("page", "1")
            .query_param("page_size", "1000");
        then.status(200).body(body);
    })
}

fn mock_mining_overview<'a>(server: &'a MockServer, run_id: &str, groups: &[&str]) -> Mock<'a> {
    let problem_groups: Vec<_> = groups
        .iter()
        .map(|prefix| serde_json::json!({"count": 1, "label": prefix, "prefix": prefix}))
        .collect();
    let body = serde_json::json!({
        "code": 0,
        "msg": "ok",
        "data": {
            "elimination_breakdown": [],
            "funnel": [],
            "kpi": {"eliminated": 0, "evaluate_methods": ["x"], "problem_count": 1,
                    "retain_rate": 1.0, "retained": 1, "total_candidates": 1,
                    "total_evaluations": 1},
            "problem_groups": problem_groups,
            "route": {"code": "RT_1", "compute_engine": "x",
                      "create_time": "2026-01-01T00:00:00Z", "creator": null,
                      "economic_logic": "x", "failure_scenarios": [], "key_inspect": "x",
                      "market_mechanism": "x", "name": "x", "tags": [],
                      "why_effective": "x"},
            "run_dir": "run",
            "run_id": run_id
        }
    })
    .to_string();
    let path = format!("/research/mining/{run_id}/overview");
    server.mock(move |when, then| {
        when.method(GET).path(path);
        then.status(200).body(body);
    })
}

/// 把编译好的测试二进制拷到 `<tmp>/<rel_bin_dir>/skz`，
/// 跟 Homebrew/Scoop 的真实目录结构对齐（见 CLAUDE.md「自更新」一节），
/// 这样从这个路径起的进程 `current_exe()` 天然落在对应渠道分支，不用造假路径。
/// `update` 测试专用：普通 `Command::cargo_bin` 起的进程永远落在 target/debug 下，
/// 测不到任何受支持渠道分支。
#[cfg(unix)]
fn fake_tool_install(tmp: &std::path::Path, rel_bin_dir: &str) -> std::path::PathBuf {
    fake_tool_install_named(tmp, rel_bin_dir, "skz")
}

#[cfg(unix)]
fn fake_tool_install_named(
    tmp: &std::path::Path,
    rel_bin_dir: &str,
    exe_name: &str,
) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin_dir = tmp.join(rel_bin_dir);
    std::fs::create_dir_all(&bin_dir).unwrap();
    let dest = bin_dir.join(exe_name);
    std::fs::copy(env!("CARGO_BIN_EXE_skz"), &dest).unwrap();
    let mut perms = std::fs::metadata(&dest).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&dest, perms).unwrap();
    copy_tree(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins"),
        &bin_dir.join("plugins"),
    );
    let manifest_path = bin_dir.join("plugins/manifest.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["cli"] = env!("CARGO_PKG_VERSION").into();
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dest
}

#[cfg(unix)]
fn copy_tree(source: &std::path::Path, destination: &std::path::Path) {
    std::fs::create_dir_all(destination).unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// 在新建的目录下写一个可执行的假包管理器 shell 脚本，返回该目录
/// （用来整个替换或前置到 PATH）。
#[cfg(unix)]
fn fake_tool_script(dir: &std::path::Path, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).unwrap();
    let script = dir.join(name);
    std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
    let mut perms = std::fs::metadata(&script).unwrap().permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script, perms).unwrap();
    dir.to_path_buf()
}

#[test]
fn markets_ok_compact_json_and_auth_header() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/market/markets")
            .header("authorization", "Bearer sk_test");
        then.status(200)
            .body(r#"[{"market":"stock","count":5464},{"market":"etf","count":1532}]"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    // 紧凑 JSON + 结尾换行，字段名/结构对齐平台
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "[{\"market\":\"stock\",\"count\":5464},{\"market\":\"etf\",\"count\":1532}]\n"
    );
}

#[test]
fn future_contracts_resolve_posts_research_read_request() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/market-data/future-contracts/resolve")
            .header("authorization", "Bearer sk_test")
            .json_body(serde_json::json!({
                "symbols": ["RB999.SHF", "RB888.SHF", "RB999.SHF"]
            }));
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[
                {"symbol":"RB999.SHF","contracts":[{"contract":"rb2601","exchange":"SHFE","index_weight":1.0}]},
                {"symbol":"RB888.SHF","contracts":[{"contract":"rb2601","exchange":"SHFE","index_weight":0.625}]},
                {"symbol":"RB999.SHF","contracts":[{"contract":"rb2601","exchange":"SHFE","index_weight":1.0}]}
            ]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "market-data",
            "future-contracts",
            "resolve",
            "RB999.SHF",
            "RB888.SHF",
            "RB999.SHF",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    m.assert();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let value = json(&out.stdout);
    assert_eq!(value["items"][0]["symbol"], "RB999.SHF");
    assert_eq!(value["items"][1]["symbol"], "RB888.SHF");
    assert_eq!(value["items"][2]["symbol"], "RB999.SHF");
    assert_eq!(value["items"][1]["contracts"][0]["index_weight"], 0.625);
}

#[test]
fn symbols_search_encodes_query_and_returns() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/market/symbols")
            .query_param("market", "stock")
            .query_param("keyword", "平安")
            .query_param("page", "1")
            .query_param("size", "5");
        then.status(200).body(
            r#"{"page":1,"size":5,"total":1,"items":[{"id":1,"name":"平安银行","symbol":"000001.SZ","market":"stock","updateAt":"2026-07-08T12:31:22.989173+00:00"}]}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "symbols",
            "--market",
            "stock",
            "--keyword",
            "平安",
            "--page",
            "1",
            "--size",
            "5",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["total"], 1);
    assert_eq!(v["items"][0]["symbol"], "000001.SZ");
    // 后端发的是 UTC（+00:00），输出统一换算成东八区
    assert_eq!(
        v["items"][0]["updateAt"],
        "2026-07-08T20:31:22.989173+08:00"
    );
}

#[test]
fn calendar_only_open_maps_to_onlyopen_true() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/market/trading-calendar")
            .query_param("exchange", "SSE")
            .query_param("onlyOpen", "true");
        then.status(200)
            .body(r#"[{"exchange":"SSE","calDate":"2026-01-05","isOpen":true,"pretradeDate":"2025-12-31"}]"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["calendar", "SSE", "--only-open"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v[0]["isOpen"], true);
    assert_eq!(v[0]["calDate"], "2026-01-05");
}

#[test]
fn empty_result_is_success_not_error() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/market/symbols");
        then.status(200)
            .body(r#"{"page":1,"size":20,"total":0,"items":[]}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["symbols", "--keyword", "zzzznomatch"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success()); // exit 0
    assert_eq!(json(&out.stdout)["total"], 0);
}

#[test]
fn invalid_api_key_is_exit_3_fix_auth() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET);
        then.status(401)
            .body(r#"{"status":401,"title":"Key 无效","errorCode":"INVALID_API_KEY"}"#);
    });
    let cfg = config_with_token("sk_bad");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_auth");
    assert_eq!(v["error"]["code"], "INVALID_API_KEY");
    assert_eq!(v["error"]["status"], 401);
}

#[test]
fn quota_exceeded_is_exit_4_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET);
        then.status(429)
            .body(r#"{"status":429,"title":"配额超限","errorCode":"QUOTA_EXCEEDED"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    m.assert_calls(1); // 不可重试：只调一次
    assert_eq!(json(&out.stderr)["error"]["action"], "give_up");
}

#[test]
fn rate_limited_retries_three_times_then_exit_5() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET);
        then.status(429)
            .body(r#"{"status":429,"title":"限流","errorCode":"RATE_LIMITED"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(3); // 1 原始 + 2 重试
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
}

#[test]
fn retry_after_header_is_parsed_into_retry_after_ms() {
    // ureq 3.x 迁移改写了 header 读取路径（http::HeaderMap 取代 2.x 的
    // resp.header()）——这条之前完全没测过，属于"改哪测哪"。
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET);
        then.status(429)
            .header("Retry-After", "0")
            .body(r#"{"status":429,"title":"限流","errorCode":"RATE_LIMITED"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(3);
    assert_eq!(json(&out.stderr)["error"]["retryAfterMs"], 0);
}

#[test]
fn no_credentials_is_exit_3_with_remediation_and_no_leak() {
    let dir = TempDir::new().unwrap(); // 空目录，无 credentials
    let out = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .arg("markets")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_auth");
    assert!(v["error"]["remediation"]["howTo"].is_string());
}

#[test]
fn bad_size_is_exit_2_before_network() {
    let dir = config_with_token("sk_test");
    // 没有 mock：校验必须在发网络前失败
    let out = skz(&dir)
        .args(["symbols", "--size", "9999"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["kind"], "args");
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn bad_date_range_is_exit_2() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir)
        .args([
            "calendar",
            "SSE",
            "--start",
            "2026-02-01",
            "--end",
            "2026-01-01",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn unknown_subcommand_is_exit_2_json() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir).arg("frobnicate").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["kind"], "args");
}

#[test]
fn version_is_json_exit_0() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir).arg("--version").output().unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert!(v["cli"].is_string());
    assert_eq!(v["contract"], "4.3"); // 契约版本被 agent 编程校验，锁死值别只判类型
}

#[test]
fn help_is_exit_0() {
    let dir = config_with_token("sk_test");
    skz(&dir).arg("--help").assert().success();
}

#[test]
fn auth_set_trims_newline_and_roundtrips() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().to_path_buf();

    // set：stdin 带尾部换行，必须被裁掉
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", &path)
        .env("HOME", &path)
        .args(["auth", "set"])
        .write_stdin("sk_trimme\n")
        .assert()
        .success();
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(creds_file(&path)).unwrap()).unwrap();
    assert_eq!(stored["version"], 1);
    assert_eq!(stored["active"], "default");
    assert_eq!(stored["identities"]["default"]["token"], "sk_trimme");
    assert_eq!(stored["identities"]["default"]["writePolicy"], "allow");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(creds_file(&path))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    // status → present:true
    let out = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", &path)
        .env("HOME", &path)
        .args(["auth", "status"])
        .output()
        .unwrap();
    assert_eq!(json(&out.stdout)["present"], true);
    assert_eq!(json(&out.stdout)["active"], "default");
    // status 不打印 token
    assert!(!String::from_utf8_lossy(&out.stdout).contains("sk_trimme"));

    // unset → present:false
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", &path)
        .env("HOME", &path)
        .args(["auth", "unset"])
        .assert()
        .success();
    let out = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", &path)
        .env("HOME", &path)
        .args(["auth", "status"])
        .output()
        .unwrap();
    assert_eq!(json(&out.stdout)["present"], false);
}

#[test]
fn auth_named_identities_require_explicit_default_and_never_print_tokens() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();

    let alice = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "add", "alice", "--read-only"])
        .write_stdin("sk_alice\n")
        .output()
        .unwrap();
    assert!(alice.status.success());
    let alice_body = json(&alice.stdout);
    assert_eq!(alice_body["name"], "alice");
    assert_eq!(alice_body["account"], "alice");
    assert_eq!(alice_body["writePolicy"], "deny");
    assert_eq!(alice_body["active"], false);

    let bob = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args([
            "auth",
            "add",
            "bob-write",
            "--account",
            "bob",
            "--allow-write",
        ])
        .write_stdin("sk_bob\n")
        .output()
        .unwrap();
    assert!(bob.status.success());

    let listed = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "list"])
        .output()
        .unwrap();
    let rendered = String::from_utf8(listed.stdout.clone()).unwrap();
    assert!(!rendered.contains("sk_alice"));
    assert!(!rendered.contains("sk_bob"));
    let list = json(&listed.stdout);
    assert!(list["active"].is_null());
    assert_eq!(list["identities"][0]["name"], "alice");
    assert_eq!(list["identities"][1]["name"], "bob-write");

    let missing_default = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .arg("markets")
        .output()
        .unwrap();
    assert_eq!(missing_default.status.code(), Some(3));
    let error = &json(&missing_default.stderr)["error"];
    assert_eq!(error["code"], "IDENTITY_REQUIRED");
    assert_eq!(error["remediation"]["requiresUserChoice"], true);
    assert_eq!(error["remediation"]["identities"][0], "alice");
}

#[test]
fn auth_use_persists_identity_policy_and_remove_clears_active() {
    let dir = TempDir::new().unwrap();
    let path = dir.path();
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "add", "alice", "--read-only"])
        .write_stdin("sk_alice")
        .assert()
        .success();

    let selected = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "use", "alice"])
        .output()
        .unwrap();
    let selected = json(&selected.stdout);
    assert_eq!(selected["active"], "alice");
    assert_eq!(selected["writePolicy"], "deny");
    assert_eq!(selected["persistent"], true);

    let status = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "status"])
        .output()
        .unwrap();
    let status = json(&status.stdout);
    assert_eq!(status["present"], true);
    assert_eq!(status["active"], "alice");
    assert_eq!(status["account"], "alice");
    assert_eq!(status["writePolicy"], "deny");
    assert_eq!(status["globalReadOnly"], false);
    assert_eq!(status["readOnly"], true);

    let removed = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "remove", "alice"])
        .output()
        .unwrap();
    assert!(removed.status.success());
    assert_eq!(json(&removed.stdout)["active"], serde_json::Value::Null);
    let status = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", path)
        .env("HOME", path)
        .args(["auth", "status"])
        .output()
        .unwrap();
    assert_eq!(json(&status.stdout)["present"], false);
}

#[test]
fn auth_add_migrates_legacy_plain_token_without_changing_default() {
    let dir = config_with_token("sk_legacy");
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "alice", "--read-only"])
        .write_stdin("sk_alice")
        .assert()
        .success();

    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(creds_file(dir.path())).unwrap()).unwrap();
    assert_eq!(stored["active"], "default");
    assert_eq!(stored["identities"]["default"]["token"], "sk_legacy");
    assert_eq!(stored["identities"]["alice"]["token"], "sk_alice");
}

#[test]
fn auth_duplicate_requires_replace_and_validates_names() {
    let dir = TempDir::new().unwrap();
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "alice", "--read-only"])
        .write_stdin("sk_one")
        .assert()
        .success();

    let duplicate = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "alice", "--allow-write"])
        .write_stdin("sk_two")
        .output()
        .unwrap();
    assert_eq!(duplicate.status.code(), Some(2));
    assert!(
        json(&duplicate.stderr)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--replace")
    );

    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "alice", "--allow-write", "--replace"])
        .write_stdin("sk_two")
        .assert()
        .success();
    let stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(creds_file(dir.path())).unwrap()).unwrap();
    assert_eq!(stored["identities"]["alice"]["token"], "sk_two");
    assert_eq!(stored["identities"]["alice"]["writePolicy"], "allow");

    let invalid = Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "Alice", "--read-only"])
        .write_stdin("sk_bad")
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
}

#[test]
fn named_read_only_identity_blocks_write_before_http() {
    let dir = TempDir::new().unwrap();
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "add", "alice", "--read-only"])
        .write_stdin("sk_alice")
        .assert()
        .success();
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "use", "alice"])
        .assert()
        .success();

    // 不启动 mock server：exit 8 本身证明请求没有进入网络层。
    let out = skz(&dir)
        .args(["route", "create"])
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(8));
    let rendered = String::from_utf8(out.stderr).unwrap();
    assert_eq!(
        json(rendered.as_bytes())["error"]["action"],
        "not_permitted"
    );
    assert!(!rendered.contains("sk_alice"));
}

#[test]
fn auth_use_changes_token_used_by_network_commands() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/market/markets")
            .header("authorization", "Bearer sk_bob");
        then.status(200).body(r#"[{"market":"stock","count":1}]"#);
    });
    let dir = TempDir::new().unwrap();
    for (name, token) in [("alice", "sk_alice"), ("bob", "sk_bob")] {
        Command::cargo_bin("skz")
            .unwrap()
            .env("XDG_CONFIG_HOME", dir.path())
            .env("HOME", dir.path())
            .args(["auth", "add", name, "--allow-write"])
            .write_stdin(token)
            .assert()
            .success();
    }
    Command::cargo_bin("skz")
        .unwrap()
        .env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .args(["auth", "use", "bob"])
        .assert()
        .success();

    let out = skz(&dir)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
}

fn config_with_named_identities(active: Option<&str>) -> TempDir {
    let dir = config_with_token("unused");
    std::fs::write(
        creds_file(dir.path()),
        serde_json::to_vec(&serde_json::json!({
            "version": 1, "active": active, "identities": {
                "alice": {"account": "alice", "token": "sk_alice", "writePolicy": "deny"},
                "bob": {"account": "bob", "token": "sk_bob", "writePolicy": "allow"}
            }
        }))
        .unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn id_selects_read_and_write_credentials_without_changing_default() {
    let server = MockServer::start();
    let markets = server.mock(|when, then| {
        when.method(GET)
            .path("/market/markets")
            .header("authorization", "Bearer sk_bob");
        then.json_body(serde_json::json!([]));
    });
    let portfolios = server.mock(|when, then| {
        when.method(GET)
            .path("/research/portfolios")
            .header("authorization", "Bearer sk_bob");
        then.json_body(serde_json::json!({"code": 0, "msg": "ok", "data": {"items": []}}));
    });
    let write = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/routes")
            .header("authorization", "Bearer sk_bob");
        then.json_body(serde_json::json!({"routeCode": "RT_1"}));
    });
    let default = server.mock(|when, then| {
        when.method(GET)
            .path("/market/markets")
            .header("authorization", "Bearer sk_alice");
        then.json_body(serde_json::json!([]));
    });
    for active in [None, Some("alice")] {
        let dir = config_with_named_identities(active);
        let before = std::fs::read(creds_file(dir.path())).unwrap();
        for args in [
            vec!["--id", "bob", "markets"],
            vec!["portfolio", "--id", "bob", "list"],
            vec!["route", "create", "--id", "bob"],
        ] {
            skz(&dir)
                .args(args)
                .env("SKZ_BASE_URL", server.base_url())
                .write_stdin(r#"{"name":"x"}"#)
                .assert()
                .success();
        }
        let fallback = skz(&dir)
            .arg("markets")
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(
            fallback.status.code(),
            Some(if active.is_some() { 0 } else { 3 })
        );
        assert_eq!(std::fs::read(creds_file(dir.path())).unwrap(), before);
    }
    markets.assert_calls(2);
    portfolios.assert_calls(2);
    write.assert_calls(2);
    default.assert_calls(1);
}

#[test]
fn id_status_and_writes_respect_selected_and_global_read_only_policy() {
    let dir = config_with_named_identities(Some("alice"));
    let server = MockServer::start();
    let requests = server.mock(|_, then| {
        then.status(500);
    });
    let before = std::fs::read(creds_file(dir.path())).unwrap();
    for (identity, global, read_only) in [
        ("alice", false, true),
        ("bob", false, false),
        ("bob", true, true),
    ] {
        let mut status = skz(&dir);
        status
            .args(["auth", "status", "--id", identity])
            .env_remove("SKZ_READ_ONLY");
        if global {
            status.env("SKZ_READ_ONLY", "1");
        }
        let out = status.output().unwrap();
        assert!(out.status.success());
        let body = json(&out.stdout);
        assert_eq!(body["active"], identity);
        assert_eq!(body["account"], identity);
        assert_eq!(body["present"], true);
        assert_eq!(body["readOnly"], read_only);
        assert_eq!(body["globalReadOnly"], global);
        assert!(!String::from_utf8_lossy(&out.stdout).contains("sk_"));
        if read_only {
            let mut write = skz(&dir);
            write
                .args(["llm-config", "delete", "config-1", "--id", identity])
                .env("SKZ_BASE_URL", server.base_url())
                .env_remove("SKZ_READ_ONLY");
            if global {
                write.env("SKZ_READ_ONLY", "1");
            }
            write.assert().code(8);
        }
    }
    requests.assert_calls(0);
    assert_eq!(std::fs::read(creds_file(dir.path())).unwrap(), before);
}

#[test]
fn id_rejects_unknown_names_and_auth_mutations_without_fallback() {
    let dir = config_with_named_identities(Some("alice"));
    let before = std::fs::read(creds_file(dir.path())).unwrap();
    let server = MockServer::start();
    let requests = server.mock(|_, then| {
        then.status(500);
    });
    for identity in ["missing", "Bob", ""] {
        for args in [
            vec!["--id", identity, "markets"],
            vec!["auth", "status", "--id", identity],
        ] {
            let out = skz(&dir)
                .args(args)
                .env("SKZ_BASE_URL", server.base_url())
                .output()
                .unwrap();
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
        }
    }
    skz(&dir)
        .args(["--id", "alice", "auth", "use", "bob"])
        .assert()
        .code(2);
    requests.assert_calls(0);
    assert_eq!(std::fs::read(creds_file(dir.path())).unwrap(), before);
}

#[test]
fn id_write_unknown_verification_keeps_selected_identity() {
    let dir = config_with_named_identities(Some("alice"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let out = skz(&dir)
        .args(["--id", "bob", "route", "create"])
        .env("SKZ_BASE_URL", base_url)
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let body = json(&out.stderr);
    let remediation = &body["error"]["remediation"];
    assert_eq!(remediation["verifyWith"], "skz --id bob factor-routes list");
    assert!(
        remediation["howTo"]
            .as_str()
            .unwrap()
            .contains("skz --id bob factor-routes list")
    );
}

#[test]
fn base_url_flag_is_rejected() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir)
        .args(["markets", "--base-url", "http://127.0.0.1:8080"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["kind"], "args");
}

#[test]
fn invalid_base_url_env_is_fix_params() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir)
        .arg("markets")
        .env("SKZ_BASE_URL", "ftp://api.example.com/open/v1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let error = &json(&out.stderr)["error"];
    assert_eq!(error["kind"], "args");
    assert_eq!(error["action"], "fix_params");
    assert!(error["message"].as_str().unwrap().contains("SKZ_BASE_URL"));
}

#[test]
fn invalid_base_url_env_does_not_break_offline_commands() {
    let dir = config_with_token("sk_test");
    let out = skz(&dir)
        .arg("--version")
        .env("SKZ_BASE_URL", "not a URL")
        .output()
        .unwrap();
    assert!(out.status.success());
}

#[test]
fn plugin_cli_requires_target_and_rejects_removed_skills_surface() {
    let dir = config_with_token("sk_test");
    for subcommand in ["install", "status", "upgrade", "uninstall"] {
        let out = skz(&dir).args(["plugin", subcommand]).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    }
    for args in [
        vec!["skills", "install", "claude"],
        vec!["plugin", "install", "claude", "--scope", "project"],
    ] {
        let out = skz(&dir).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    }
}

#[cfg(unix)]
#[test]
fn plugin_claude_lifecycle_uses_native_adapter_and_receipt() {
    let dir = config_with_token("sk_test");
    let log = dir.path().join("claude-args");
    let fakebin = fake_tool_script(
        &dir.path().join("fakebin"),
        "claude",
        &format!(
            "echo \"$@\" >> '{}'\nprintf '%s\\n' '{{\"plugins\":[{{\"name\":\"skz\"}}]}}'",
            log.display()
        ),
    );

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "install", "claude"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(json(&out.stdout)["plugin"], "skz");
    assert!(
        dir.path()
            .join(".skz/plugins/claude/.skz-plugin-install.json")
            .is_file()
    );

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "status", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let status = json(&out.stdout);
    assert_eq!(status["installed"], true);
    assert_eq!(status["needs_upgrade"], false);

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "upgrade", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "uninstall", "claude"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!dir.path().join(".skz/plugins/claude").exists());

    let calls = std::fs::read_to_string(log).unwrap();
    assert!(calls.contains("plugin marketplace add"));
    assert!(calls.contains("plugin install skz@skz --scope user"));
    assert!(calls.contains("plugin marketplace update skz"));
    assert!(calls.contains("plugin update skz@skz --scope user"));
    assert!(calls.contains("plugin uninstall skz@skz --scope user"));
}

#[cfg(unix)]
#[test]
fn plugin_install_rejects_foreign_legacy_skill_before_writing() {
    let dir = config_with_token("sk_test");
    let foreign = dir.path().join(".claude/skills/skz-factor");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("SKILL.md"), "foreign").unwrap();
    let fakebin = fake_tool_script(&dir.path().join("fakebin"), "claude", "exit 0");

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "install", "claude"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    assert_eq!(
        std::fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign"
    );
    assert!(!dir.path().join(".skz/plugins/claude/source").exists());
}

#[cfg(unix)]
#[test]
fn plugin_install_dispatches_each_native_adapter() {
    let dir = config_with_token("sk_test");
    let fakebin = dir.path().join("fakebin");
    for harness in ["codex", "openclaw", "hermes"] {
        let log = dir.path().join(format!("{harness}-args"));
        fake_tool_script(
            &fakebin,
            harness,
            &format!(
                "echo \"$@\" >> '{}'; echo '{{\"name\":\"skz\"}}'",
                log.display()
            ),
        );
        let out = skz(&dir)
            .env("PATH", &fakebin)
            .args(["plugin", "install", harness])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{harness}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(
        std::fs::read_to_string(dir.path().join("codex-args"))
            .unwrap()
            .contains("plugin add skz@skz")
    );
    assert!(
        std::fs::read_to_string(dir.path().join("openclaw-args"))
            .unwrap()
            .contains("plugins install --marketplace")
    );
    assert!(
        std::fs::read_to_string(dir.path().join("hermes-args"))
            .unwrap()
            .contains("plugins enable skz")
    );
    assert!(dir.path().join(".hermes/plugins/skz/plugin.yaml").is_file());
}

#[cfg(unix)]
#[test]
fn plugin_dsh_lifecycle_copies_skills_without_invoking_dsh() {
    let dir = config_with_token("sk_test");
    let fakebin = dir.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    let log = dir.path().join("dsh-args");
    fake_tool_script(
        &fakebin,
        "dsh",
        &format!("echo \"$@\" >> '{}'\nexit 1", log.display()),
    );
    std::fs::create_dir_all(dir.path().join(".dsh")).unwrap();
    std::fs::create_dir_all(dir.path().join(".dsh/skills/unrelated")).unwrap();
    std::fs::write(dir.path().join(".dsh/skills/unrelated/SKILL.md"), "keep me").unwrap();

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "install", "dsh"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let installed = json(&out.stdout);
    assert_eq!(installed["target"], "dsh");
    assert_eq!(installed["plugin"], "skz");
    assert!(
        installed["note"]
            .as_str()
            .unwrap()
            .contains("skill-filesystem")
    );
    assert!(!log.exists(), "dsh CLI must not be invoked");
    for name in include_str!("../plugin-src/skills.txt").lines() {
        assert!(
            dir.path()
                .join(format!(".dsh/skills/{name}/SKILL.md"))
                .is_file(),
            "missing {name}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join(".dsh/skills/unrelated/SKILL.md")).unwrap(),
        "keep me"
    );
    assert!(
        dir.path()
            .join(".skz/plugins/dsh/.skz-plugin-install.json")
            .is_file()
    );

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "status", "dsh"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let status = json(&out.stdout);
    assert_eq!(status["installed"], true);
    assert_eq!(status["needs_upgrade"], false);

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "upgrade", "dsh"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!log.exists(), "upgrade must not invoke dsh CLI");

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "uninstall", "dsh"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!dir.path().join(".skz/plugins/dsh").exists());
    for name in include_str!("../plugin-src/skills.txt").lines() {
        assert!(
            !dir.path().join(format!(".dsh/skills/{name}")).exists(),
            "left behind {name}"
        );
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join(".dsh/skills/unrelated/SKILL.md")).unwrap(),
        "keep me"
    );
}

#[cfg(unix)]
#[test]
fn plugin_status_detects_and_upgrade_repairs_live_content_damage() {
    use std::os::unix::fs::PermissionsExt;
    for target in ["dsh", "hermes"] {
        let dir = config_with_token("sk_test");
        let fakebin = dir.path().join("fakebin");
        std::fs::create_dir_all(&fakebin).unwrap();
        fake_tool_script(&fakebin, target, "exit 0");
        let invoke = |verb: &str| {
            let out = skz(&dir)
                .env("PATH", &fakebin)
                .args(["plugin", verb, target])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            json(&out.stdout)
        };
        invoke("install");
        assert_eq!(invoke("status")["needs_upgrade"], false);
        let live = dir.path().join(if target == "dsh" {
            ".dsh/skills/skz-openapi"
        } else {
            ".hermes/plugins/skz/skills/skz-openapi"
        });
        for damage in ["missing", "changed", "mode"] {
            let path = live.join(if damage == "missing" {
                "references/overview.md"
            } else {
                "scripts/verify_write.py"
            });
            match damage {
                "missing" => std::fs::remove_file(&path).unwrap(),
                "changed" => std::fs::write(&path, "broken").unwrap(),
                "mode" => {
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap()
                }
                _ => unreachable!(),
            }
            let status = invoke("status");
            assert_eq!(status["content_ok"], false, "{target}/{damage}");
            assert_eq!(status["installed"], false, "{target}/{damage}");
            assert_eq!(status["needs_upgrade"], true, "{target}/{damage}");
            invoke("upgrade");
            let status = invoke("status");
            assert_eq!(status["installed"], true, "{target}/{damage}");
            assert_eq!(status["needs_upgrade"], false, "{target}/{damage}");
        }
    }
}

#[cfg(unix)]
#[test]
fn plugin_dsh_legacy_receipt_does_not_own_new_skills() {
    let legacy_skills = [
        "skz-factor",
        "skz-candidate",
        "skz-strategy",
        "skz-guide",
        "skz-create-problem",
        "skz-portfolio",
        "skz-wallet",
    ];
    let new_skills = ["skz-openapi", "skz-auto-research"];
    for (operation, unmanaged_skill) in [
        ("upgrade", "skz-openapi"),
        ("upgrade", "skz-auto-research"),
        ("uninstall", "skz-openapi"),
        ("uninstall", "skz-auto-research"),
    ] {
        let dir = config_with_token("sk_test");
        std::fs::create_dir_all(dir.path().join(".dsh")).unwrap();
        let out = skz(&dir)
            .args(["plugin", "install", "dsh"])
            .output()
            .unwrap();
        assert!(out.status.success());
        let receipt_path = dir.path().join(".skz/plugins/dsh/.skz-plugin-install.json");
        let mut receipt = json(&std::fs::read(&receipt_path).unwrap());
        for skill in new_skills {
            assert!(
                receipt["skills"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|value| value == skill)
            );
        }
        for skill in receipt["skills"].as_array().unwrap() {
            let name = skill.as_str().unwrap();
            if !legacy_skills.contains(&name) {
                std::fs::remove_dir_all(dir.path().join(".dsh/skills").join(name)).unwrap();
            }
        }
        receipt.as_object_mut().unwrap().remove("skills");
        let old_receipt = serde_json::to_vec(&receipt).unwrap();
        std::fs::write(&receipt_path, &old_receipt).unwrap();
        let unmanaged = dir.path().join(".dsh/skills").join(unmanaged_skill);
        std::fs::create_dir(&unmanaged).unwrap();
        std::fs::write(unmanaged.join("notes.txt"), "user content").unwrap();
        let out = skz(&dir)
            .args(["plugin", operation, "dsh"])
            .output()
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(unmanaged.join("notes.txt")).unwrap(),
            "user content"
        );
        if operation == "upgrade" {
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(std::fs::read(&receipt_path).unwrap(), old_receipt);
            // With the conflict removed, the legacy installation migrates and
            // the new receipt owns the new skills for subsequent uninstallation.
            std::fs::remove_dir_all(&unmanaged).unwrap();
            let out = skz(&dir)
                .args(["plugin", "upgrade", "dsh"])
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
            let receipt = json(&std::fs::read(&receipt_path).unwrap());
            for skill in new_skills {
                assert!(
                    dir.path()
                        .join(".dsh/skills")
                        .join(skill)
                        .join("SKILL.md")
                        .is_file()
                );
                assert!(
                    receipt["skills"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|value| value == skill)
                );
            }
            let out = skz(&dir)
                .args(["plugin", "uninstall", "dsh"])
                .output()
                .unwrap();
            assert!(out.status.success());
            for skill in new_skills {
                assert!(!dir.path().join(".dsh/skills").join(skill).exists());
            }
        } else {
            assert!(out.status.success());
            assert!(!dir.path().join(".dsh/skills/skz-guide").exists());
        }
    }
}

#[cfg(unix)]
#[test]
fn plugin_install_rejects_foreign_dsh_skill_before_writing() {
    let dir = config_with_token("sk_test");
    let foreign = dir.path().join(".dsh/skills/skz-guide");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("SKILL.md"), "foreign").unwrap();
    let fakebin = dir.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "install", "dsh"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    assert_eq!(
        std::fs::read_to_string(foreign.join("SKILL.md")).unwrap(),
        "foreign"
    );
    assert!(!dir.path().join(".skz/plugins/dsh/source").exists());
}

#[cfg(unix)]
#[test]
fn plugin_install_dsh_requires_home_or_binary() {
    let dir = config_with_token("sk_test");
    let fakebin = dir.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .args(["plugin", "install", "dsh"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let error = json(&out.stderr);
    let message = error["error"]["message"].as_str().unwrap();
    assert!(message.contains("找不到 `dsh`"), "{message}");
}

#[cfg(unix)]
#[test]
fn plugin_install_dsh_honors_dsh_home() {
    let dir = config_with_token("sk_test");
    let fakebin = dir.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    let dsh_home = dir.path().join("custom-dsh");
    std::fs::create_dir_all(&dsh_home).unwrap();

    let out = skz(&dir)
        .env("PATH", &fakebin)
        .env("DSH_HOME", &dsh_home)
        .args(["plugin", "install", "dsh"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(dsh_home.join("skills/skz-guide/SKILL.md").is_file());
    for name in include_str!("../plugin-src/skills.txt").lines() {
        assert!(
            !dir.path().join(format!(".dsh/skills/{name}")).exists(),
            "left behind {name}"
        );
    }
}

#[cfg(unix)]
#[test]
fn plugin_install_reports_manual_commands_when_harness_cannot_start() {
    use std::os::unix::fs::PermissionsExt;

    let dir = config_with_token("sk_test");
    let fakebin = dir.path().join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    for (target, command) in [
        (
            "claude",
            "claude plugin marketplace add 'PLACEHOLDER'\nclaude plugin install skz@skz --scope user",
        ),
        (
            "codex",
            "codex plugin marketplace add 'PLACEHOLDER'\ncodex plugin add skz@skz",
        ),
        (
            "openclaw",
            "openclaw plugins install --marketplace 'PLACEHOLDER' skz",
        ),
        ("hermes", "hermes plugins enable skz"),
    ] {
        let executable = fakebin.join(target);
        std::fs::write(
            &executable,
            "#!/definitely/missing/skz-harness-interpreter\n",
        )
        .unwrap();
        let mut permissions = std::fs::metadata(&executable).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&executable, permissions).unwrap();

        let out = skz(&dir)
            .env("PATH", &fakebin)
            .args(["plugin", "install", target])
            .output()
            .unwrap();
        assert!(!out.status.success());
        let error = json(&out.stderr)["error"]["message"]
            .as_str()
            .unwrap()
            .to_string();
        let source = dir
            .path()
            .join(format!(".skz/plugins/{target}/source"))
            .display()
            .to_string();
        assert!(error.contains(&format!("cannot run {target}:")), "{error}");
        assert!(
            error.contains(&command.replace("PLACEHOLDER", &source)),
            "{error}"
        );
    }
}

// ── 自更新（`update`）────────────────────────────────────────────────
// `update` 零 HTTP 调用，测试都不需要 `config_with_token`。

#[test]
fn update_unknown_channel_reports_public_install_remediation() {
    // 普通 cargo 测试二进制天然落在 target/debug 下，不在任何受支持安装目录里，
    // 不用特殊布置就能测到"识别不出渠道"这条默认分支。
    let dir = TempDir::new().unwrap();
    let out = skz(&dir).arg("update").output().unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "unknown");
    assert_eq!(v["attempted"], false);
    assert_eq!(v["updated"], false);
    assert!(v.get("cli_after").is_none(), "cli_after 不该出现");

    let remediation = v["remediation"].to_string();
    assert!(remediation.contains("brew install sheng-ke-zhi/tap/skz"));
    assert!(remediation.contains("brew tap --custom-remote"));
    assert!(remediation.contains("https://github.com/sheng-ke-zhi/skz-quant-cli"));
    assert!(!remediation.contains("scoop-bucket"));
    assert!(remediation.contains("scoop bucket add skz"));
    assert!(remediation.contains("scoop install skz"));
    assert!(!remediation.contains("--index-url"));
    assert!(
        !remediation.to_lowercase().contains("release"),
        "修复指引不该绕到 GitHub Release：{remediation}"
    );
}

#[cfg(unix)]
#[test]
fn update_brew_channel_passes_expected_argv_and_confirms_unchanged_version() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install(tmp.path(), "Cellar/skz/0.1.9/bin");
    fake_tool_install(tmp.path(), "opt/skz/bin");
    let recorded = tmp.path().join("recorded-args.txt");
    let scripts_dir = fake_tool_script(
        &tmp.path().join("fakebin"),
        "brew",
        &format!("echo \"$@\" > \"{}\"\n", recorded.display()),
    );

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "brew");
    assert_eq!(v["attempted"], true);
    assert_eq!(v["updated"], false);
    assert_eq!(
        std::fs::read_to_string(&recorded).unwrap().trim(),
        "upgrade skz"
    );
}

#[cfg(unix)]
#[test]
fn update_brew_channel_uses_opt_version_for_staleness() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install(tmp.path(), "Cellar/skz/0.1.9/bin");
    let stable = tmp.path().join("opt/skz/bin/skz");
    std::fs::create_dir_all(stable.parent().unwrap()).unwrap();
    let script_body = format!(
        "cat > \"{}\" <<'EOF'\n#!/bin/sh\necho '{{\"cli\":\"9.9.9\",\"contract\":\"9.9\"}}'\nEOF\nchmod +x \"{}\"\n",
        stable.display(),
        stable.display()
    );
    let scripts_dir = fake_tool_script(&tmp.path().join("fakebin"), "brew", &script_body);
    fake_tool_script(
        &scripts_dir,
        "claude",
        "echo '{\"plugins\":[{\"name\":\"skz\"}]}'",
    );
    let tool_path = format!("{}:/usr/bin:/bin", scripts_dir.display());

    let state = tmp.path().join(".skz/plugins/claude");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join(".skz-plugin-install.json"),
        format!(
            r#"{{"plugin":"skz","target":"claude","cli":"{}","contract":"9.9","digest":"old"}}"#,
            env!("CARGO_PKG_VERSION")
        ),
    )
    .unwrap();

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", tool_path)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "brew");
    assert_eq!(v["updated"], true);
    assert_eq!(v["cli_after"], "9.9.9");
    let stale = v["plugins"]["stale"].as_array().unwrap();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0]["installed_cli"], env!("CARGO_PKG_VERSION"));
}

#[cfg(unix)]
#[test]
fn update_brew_channel_skips_plugins_when_opt_path_is_unavailable() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install(tmp.path(), "Cellar/skz/0.1.9/bin");
    let scripts_dir = fake_tool_script(&tmp.path().join("fakebin"), "brew", "exit 0");

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "brew");
    assert!(v["updated"].is_null());
    assert_eq!(v["plugins"]["evaluated"], false);
    assert!(v["plugins"]["skip_reason"].is_string());
}

#[cfg(unix)]
#[test]
fn update_brew_channel_nonzero_exit_is_retry_later() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install(tmp.path(), "Cellar/skz/0.1.9/bin");
    let scripts_dir = fake_tool_script(
        &tmp.path().join("fakebin"),
        "brew",
        "echo brew-failed >&2; exit 1",
    );

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["kind"], "subprocess");
    assert_eq!(v["error"]["action"], "retry_later");
    assert!(
        v["error"]["remediation"]["howTo"]
            .as_str()
            .unwrap()
            .contains("brew upgrade skz")
    );
}

#[cfg(unix)]
#[test]
fn update_scoop_channel_passes_expected_argv_and_confirms_unchanged_version() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install_named(tmp.path(), "scoop/apps/skz/0.1.9", "skz.exe");
    fake_tool_install_named(tmp.path(), "scoop/apps/skz/current", "skz.exe");
    let recorded = tmp.path().join("recorded-args.txt");
    let scripts_dir = fake_tool_script(
        &tmp.path().join("fakebin"),
        "scoop",
        &format!("echo \"$@\" > \"{}\"\n", recorded.display()),
    );

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "scoop");
    assert_eq!(v["attempted"], true);
    assert_eq!(v["updated"], false);
    assert_eq!(
        std::fs::read_to_string(&recorded).unwrap().trim(),
        "update skz"
    );
}

#[cfg(unix)]
#[test]
fn update_scoop_channel_uses_current_path_after_version_change() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install_named(tmp.path(), "scoop/apps/skz/0.1.9", "skz.exe");
    let stable = tmp.path().join("scoop/apps/skz/current/skz.exe");
    std::fs::create_dir_all(stable.parent().unwrap()).unwrap();
    let script_body = format!(
        "cat > \"{}\" <<'EOF'\n#!/bin/sh\necho '{{\"cli\":\"8.8.8\",\"contract\":\"8.8\"}}'\nEOF\nchmod +x \"{}\"\n",
        stable.display(),
        stable.display()
    );
    let scripts_dir = fake_tool_script(&tmp.path().join("fakebin"), "scoop", &script_body);
    let path_with_real_tools = format!(
        "{}:{}",
        scripts_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", path_with_real_tools)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "scoop");
    assert_eq!(v["updated"], true);
    assert_eq!(v["cli_after"], "8.8.8");
}

#[cfg(unix)]
#[test]
fn update_scoop_channel_skips_plugins_when_current_path_is_unavailable() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install_named(tmp.path(), "scoop/apps/skz/0.1.9", "skz.exe");
    let scripts_dir = fake_tool_script(&tmp.path().join("fakebin"), "scoop", "exit 0");

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["channel"], "scoop");
    assert!(v["updated"].is_null());
    assert_eq!(v["plugins"]["evaluated"], false);
}

#[cfg(unix)]
#[test]
fn update_scoop_channel_nonzero_exit_is_retry_later() {
    let tmp = TempDir::new().unwrap();
    let exe = fake_tool_install_named(tmp.path(), "scoop/apps/skz/0.1.9", "skz.exe");
    let scripts_dir = fake_tool_script(
        &tmp.path().join("fakebin"),
        "scoop",
        "echo scoop-failed >&2; exit 1",
    );

    let out = std::process::Command::new(&exe)
        .arg("update")
        .env("HOME", tmp.path())
        .env("XDG_CONFIG_HOME", tmp.path())
        .env("PATH", &scripts_dir)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["kind"], "subprocess");
    assert_eq!(v["error"]["action"], "retry_later");
    assert!(
        v["error"]["remediation"]["howTo"]
            .as_str()
            .unwrap()
            .contains("scoop update skz")
    );
}

#[test]
fn update_reports_no_stale_plugins_when_none_installed() {
    let dir = TempDir::new().unwrap();
    let out = skz(&dir).arg("update").env("PATH", "").output().unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["plugins"]["evaluated"], true);
    assert_eq!(v["plugins"]["stale"].as_array().unwrap().len(), 0);
}

// 交互式 TTY 问答分支（真终端场景下人真的按 y/Enter）没有自动化覆盖——这仓库没有
// PTY 测试设施，assert_cmd/std::process::Command 默认管道所有 stdio，搭不出真终端。
// 仅人工验证，不假装有覆盖。

// ── 策略业务：写 + 读 ────────────────────────────────────────────────

#[test]
fn route_create_reads_stdin_json_and_returns_routecode() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/routes")
            .header("authorization", "Bearer sk_test")
            .json_body(serde_json::json!({"name": "放量突破", "market_mechanism": "趋势跟踪"}));
        then.status(200).body(r#"{"routeCode":"RT_1"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"放量突破","market_mechanism":"趋势跟踪"}"#)
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "{\"routeCode\":\"RT_1\"}\n"
    );
}

#[test]
fn route_create_invalid_market_mechanism_422_is_fix_params() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/routes");
        then.status(422)
            .body(r#"{"code":42201,"msg":"market_mechanism 非法","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x","market_mechanism":"自创机制"}"#)
        .output()
        .unwrap();
    m.assert_calls(1);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn route_create_empty_stdin_is_exit_2_before_network() {
    let cfg = config_with_token("sk_test");
    // 无 mock：空 stdin 必须在发网络前失败
    let out = skz(&cfg)
        .args(["route", "create"])
        .write_stdin("")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn route_create_malformed_json_is_exit_2() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "create"])
        .write_stdin("not json at all")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn problem_create_unwraps_envelope() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200)
            .body(r#"{"code":0,"msg":"success","data":{"code":"PRB_1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"银行股短期动量"}"#)
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "{\"problemCode\":\"PRB_1\"}\n"
    );
}

#[test]
fn problem_delete_sends_delete_without_body_and_returns_ack() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE).path("/research/problems/PRB_1");
        then.status(200)
            .body(r#"{"code":0,"msg":"删除成功","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "delete", "PRB_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert!(out.status.success());
    m.assert_calls(1);
    assert_eq!(
        json(&out.stdout),
        serde_json::json!({
            "code": "PRB_1",
            "deleted": true
        })
    );
}

#[test]
fn problem_delete_surfaces_forbidden_and_not_found() {
    for (status, response_code, expected_exit, expected_action) in
        [(403, 40301, 3, "fix_auth"), (404, 40400, 2, "fix_params")]
    {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(DELETE).path("/research/problems/PRB_1");
            then.status(status).body(format!(
                r#"{{"code":{response_code},"msg":"cannot delete","data":null}}"#
            ));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["problem", "delete", "PRB_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(expected_exit));
        m.assert_calls(1);
        let error = json(&out.stderr);
        assert_eq!(error["error"]["action"], expected_action);
        assert_eq!(error["error"]["code"], response_code.to_string());
    }
}

#[test]
fn problem_delete_write_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE).path("/research/problems/PRB_1");
        then.status(503)
            .body(r#"{"code":50301,"msg":"上游不可用","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "delete", "PRB_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1);
}

#[test]
fn problem_delete_network_error_verifies_problem_detail() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "delete", "PRB_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59924")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(7));
    let error = json(&out.stderr);
    assert_eq!(error["error"]["action"], "check_existing");
    assert_eq!(error["error"]["retryable"], false);
    assert_eq!(
        error["error"]["remediation"]["verifyWith"],
        "skz problem get <code>"
    );
}

#[test]
fn problem_create_rejects_symbols_without_market_suffix_before_request() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200)
            .body(r#"{"code":0,"msg":"success","data":{"code":"PRB_1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    for dataset in ["stock", "etf", "future"] {
        let body = serde_json::json!({
            "dataset": dataset,
            "name": "银行股短期动量",
            "symbols": ["000001", "600000.SH"]
        });
        let out = skz(&cfg)
            .args(["problem", "create"])
            .env("SKZ_BASE_URL", server.base_url())
            .write_stdin(body.to_string())
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(2), "dataset={dataset}");
        let err = json(&out.stderr);
        assert_eq!(err["error"]["action"], "fix_params");
        assert!(err["error"]["message"].as_str().unwrap().contains("000001"));
        assert!(
            err["error"]["message"]
                .as_str()
                .unwrap()
                .contains("skz symbols --keyword")
        );
    }
    m.assert_calls(0);
}

#[test]
fn problem_create_skips_symbol_suffix_validation_for_other_or_missing_dataset() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200)
            .body(r#"{"code":0,"msg":"success","data":{"code":"PRB_1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    for body in [
        serde_json::json!({"dataset": "index", "symbols": ["000001"]}),
        serde_json::json!({"symbols": ["000001"]}),
    ] {
        let out = skz(&cfg)
            .args(["problem", "create"])
            .env("SKZ_BASE_URL", server.base_url())
            .write_stdin(body.to_string())
            .output()
            .unwrap();

        assert!(out.status.success());
    }
    m.assert_calls(2);
}

#[test]
fn problem_create_accepts_qualified_symbols() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/problems")
            .json_body(serde_json::json!({
                "dataset": "stock",
                "name": "银行股短期动量",
                "symbols": ["000001.SZ", "600000.SH"]
            }));
        then.status(200)
            .body(r#"{"code":0,"msg":"success","data":{"code":"PRB_1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(
            r#"{"dataset":"stock","name":"银行股短期动量","symbols":["000001.SZ","600000.SH"]}"#,
        )
        .output()
        .unwrap();

    assert!(out.status.success());
    m.assert_calls(1);
}

#[test]
fn problem_create_bad_envelope_is_exit_6() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200)
            .body(r#"{"code":1,"msg":"字段缺失","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    assert_eq!(json(&out.stderr)["error"]["action"], "internal");
}

#[test]
fn portfolio_list_returns_items() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/portfolios")
            .header("authorization", "Bearer sk_test");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[
                {"code":"PF_1","description":"","status":"实盘","base_market":"stock",
                 "base_freq":"1d","symbol_count":3,"strategy_count":2,
                 "sdt":"2024-01-01","edt":"2026-01-01",
                 "annual_return":0.12,"sharpe":1.1,"max_drawdown":-0.1,"abs_return":0.3,
                 "has_performance":true}
            ]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "list"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["items"][0]["code"], "PF_1");
    assert_eq!(v["items"][0]["has_performance"], true);
    assert!(v["items"][0].get("job_status").is_none());
}

#[test]
fn portfolio_position_risk_preserves_source_values_in_read_only_mode() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    let payload = serde_json::json!({"available": true, "rows": [{
        "dt": "2026-10-30T23:00:00Z", "total_risk": 1.25, "long_risk": 1.0,
        "short_risk": 0.25, "net_exposure": -0.0000002, "max_single_risk": 0.4,
        "herfindahl": 0.32, "long_short_ratio": null
    }]});
    for options in [
        vec![],
        vec![
            "--sdt",
            "2026-10-01",
            "--edt",
            "2026-10-31",
            "--granularity",
            "daily",
        ],
        vec!["--granularity", "raw"],
    ] {
        let mut m = server.mock(|when, then| {
            let when = when
                .method(GET)
                .path("/research/portfolios/PF_1/position-risk")
                .header("authorization", "Bearer sk_test");
            if options.contains(&"daily") {
                when.query_param("sdt", "2026-10-01")
                    .query_param("edt", "2026-10-31")
                    .query_param("granularity", "daily");
            } else if options.contains(&"raw") {
                when.query_param("granularity", "raw");
            } else {
                when.query_param_missing("sdt")
                    .query_param_missing("edt")
                    .query_param_missing("granularity");
            }
            then.status(200)
                .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": payload}));
        });
        let out = skz(&cfg)
            .args(["portfolio", "position-risk", "PF_1"])
            .args(options)
            .env("SKZ_READ_ONLY", "1")
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        m.assert_calls(1);
        assert_eq!(json(&out.stdout), payload);
        assert!(out.stderr.is_empty());
        assert_eq!(out.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
        m.delete();
    }
}

#[test]
fn portfolio_position_risk_defaults_and_empty_states() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    for available in [false, true] {
        let payload = serde_json::json!({"available": available, "rows": []});
        let mut m = server.mock(|when, then| {
            when.method(GET)
                .path("/research/portfolios/PF_1/position-risk")
                .is_true(|req| req.query_params().is_empty());
            then.status(200)
                .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": payload}));
        });
        let out = skz(&cfg)
            .args(["portfolio", "position-risk", "PF_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert_calls(1);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(json(&out.stdout), payload);
        m.delete();
    }
}

#[test]
fn portfolio_position_risk_rejects_invalid_filters_before_request() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });
    let cfg = config_with_token("sk_test");
    for args in [
        vec!["PF_1", "--sdt", "2026-02-30"],
        vec!["PF_1", "--edt", "bad"],
        vec!["PF_1", "--edt", "20261031"],
        vec!["PF_1", "--sdt", "2026-11-01", "--edt", "2026-10-01"],
        vec!["PF_1", "--granularity", "weekly"],
        vec![" "],
    ] {
        let out = skz(&cfg)
            .args(["portfolio", "position-risk"])
            .args(args)
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    }
    m.assert_calls(0);
}

#[test]
fn portfolio_position_risk_propagates_api_error_and_retries_only_transient_errors() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    for (status, api_code, calls, exit) in [(404, 40400, 1, 2), (503, 50300, 3, 5)] {
        let mut m = server.mock(|when, then| {
            when.method(GET)
                .path("/research/portfolios/MISSING/position-risk");
            then.status(status).header("Retry-After", "0").json_body(
                serde_json::json!({"code": api_code, "msg": "unavailable", "data": null}),
            );
        });
        let out = skz(&cfg)
            .args(["portfolio", "position-risk", "MISSING"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(exit),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        m.assert_calls(calls);
        assert!(out.stdout.is_empty());
        assert_eq!(json(&out.stderr)["error"]["status"], status);
        m.delete();
    }
}

#[test]
fn portfolio_latest_positions_uses_uncached_endpoint_and_preserves_snapshots() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    for payload in [
        serde_json::json!({"latest_weights": [{"symbol": "LONG", "weight": 0.5}, {"symbol": "SHORT", "weight": -0.2}], "latest_weights_at": "2026-10-10T021500"}),
        serde_json::json!({"latest_weights": [], "latest_weights_at": "2026-10-10T023000"}),
        serde_json::json!({"latest_weights": [], "latest_weights_at": ""}),
    ] {
        let mut m = server.mock(|when, then| {
            when.method(GET)
                .path("/research/portfolios/PF_1/positions/latest")
                .header("authorization", "Bearer sk_test")
                .header("cache-control", "no-cache, no-store");
            then.status(200)
                .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": payload}));
        });
        let out = skz(&cfg)
            .args(["portfolio", "latest-positions", "PF_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert_calls(1);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(json(&out.stdout), payload);
        m.delete();
    }
}

#[test]
fn portfolio_chinese_alias_is_encoded_once_under_api_prefix() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    for (command, suffix) in [
        ("latest-positions", "/positions/latest"),
        ("config", "/config"),
    ] {
        let m = server.mock(|when, then| {
            when.method(GET).path(format!(
                "/open/v1/research/portfolios/%E7%A8%B3%E5%81%A5%E7%BB%84%E5%90%881sss{suffix}"
            ));
            then.status(404).json_body(serde_json::json!({
                "code": 40400, "msg": "组合别名不存在或已停用", "data": null
            }));
        });
        let out = skz(&cfg)
            .args(["portfolio", command, "稳健组合1sss"])
            .env("SKZ_BASE_URL", format!("{}/open/v1", server.base_url()))
            .output()
            .unwrap();
        m.assert_calls(1);
        assert_eq!(json(&out.stderr)["error"]["status"], 404);
    }
}

#[test]
fn portfolio_latest_positions_propagates_missing_portfolio() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/portfolios/MISSING/positions/latest");
        then.status(404).json_body(
            serde_json::json!({"code": 40400, "msg": "portfolio not found", "data": null}),
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "latest-positions", "MISSING"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert_calls(1);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["error"]["status"], 404);
}

#[test]
fn portfolio_config_preserves_original_toml_in_read_only_mode() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    for toml in [
        "# 组合注释\r\nportfolio_code = 'PF_1'\r\n\r\n[custom]\r\nfield = '保留'\r\n",
        "invalid = [",
        "",
    ] {
        let payload = serde_json::json!({"toml": toml});
        let mut m = server.mock(|when, then| {
            when.method(GET)
                .path("/research/portfolios/PF_1/config")
                .header("authorization", "Bearer sk_test");
            then.status(200)
                .header("cache-control", "private, no-store")
                .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": payload}));
        });
        let out = skz(&cfg)
            .args(["portfolio", "config", "PF_1"])
            .env("SKZ_READ_ONLY", "1")
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert_calls(1);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(json(&out.stdout), payload);
        m.delete();
    }
}

#[test]
fn portfolio_config_propagates_missing_config_without_retrying() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/portfolios/MISSING/config");
        then.status(404).json_body(serde_json::json!({
            "code": 40400, "msg": "数据不存在或尚未生成", "data": null
        }));
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "config", "MISSING"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert_calls(1);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert_eq!(json(&out.stderr)["error"]["status"], 404);
}

#[test]
fn portfolio_get_returns_detail() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/portfolios/PF_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{
                "meta":{"code":"PF_1","status":"实盘","base_market":"stock","base_freq":"1d",
                        "price_field":"close","rebalance_method":"equal_weight",
                        "lookback_days":60,"fee_bp":0.0,"digits":2,"symbol_count":3,
                        "sdt":"2024-01-01","edt":"2026-01-01"},
                "compare":{},"nav":{},"positions":{},"has_performance":false
            }}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "get", "PF_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["meta"]["code"], "PF_1");
    assert_eq!(json(&out.stdout)["has_performance"], false);
}

#[test]
fn portfolio_get_without_performance_is_still_readable() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/portfolios/PF_EMPTY");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{
                "meta":{"code":"PF_EMPTY","status":"实盘","base_market":"stock","base_freq":"1d",
                        "price_field":"close","rebalance_method":"equal_weight","lookback_days":60,
                        "fee_bp":0.0,"digits":2,"symbol_count":0,"sdt":"","edt":""},
                "compare":{},"nav":{},"positions":{},"has_performance":false
            }}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "get", "PF_EMPTY"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["has_performance"], false);
}

#[test]
fn portfolio_refresh_posts_once_without_retrying() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/portfolios/PF_EMPTY/refresh")
            .header("authorization", "Bearer sk_test");
        then.status(202).body(
            r#"{"code":0,"msg":"已受理，正在后台刷新组合数据","data":{"portfolio_code":"PF_EMPTY","status":"pending"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "refresh", "PF_EMPTY"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["portfolio_code"], "PF_EMPTY");
    assert_eq!(json(&out.stdout)["status"], "pending");
}

#[test]
fn portfolio_create_reads_stdin_and_returns_ack() {
    let server = MockServer::start();
    let portfolios = mock_portfolios(&server, &[]);
    let strategies = mock_live_strategies(&server, &["STS_1"]);
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/portfolios")
            .header("authorization", "Bearer sk_test")
            .json_body(serde_json::json!({
                "portfolio_code": "PF_1",
                "candidate_strategies": ["STS_1"],
                "rebalance_dates": ["2025-01-01"],
                "base_market": "stock"
            }));
        then.status(202).body(
            r#"{"code":0,"msg":"已受理，正在后台生成","data":{"portfolio_code":"PF_1","status":"pending"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(
            r#"{"portfolio_code":"PF_1","candidate_strategies":["STS_1"],"rebalance_dates":["2025-01-01"],"base_market":"stock"}"#,
        )
        .output()
        .unwrap();
    m.assert();
    portfolios.assert();
    strategies.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["portfolio_code"], "PF_1");
    assert_eq!(v["status"], "pending");
}

#[test]
fn portfolio_create_rejects_existing_code_before_paid_request() {
    let server = MockServer::start();
    mock_portfolios(&server, &["PF_1"]);
    let post = server.mock(|when, then| {
        when.method(POST).path("/research/portfolios");
        then.status(202);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(
            r#"{"portfolio_code":"PF_1","candidate_strategies":["STS_1"],"rebalance_dates":["2025-01-01"],"base_market":"stock"}"#,
        )
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(
        json(&out.stderr)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("已存在")
    );
    post.assert_calls(0);
}

#[test]
fn portfolio_create_rejects_non_live_candidate_before_paid_request() {
    let server = MockServer::start();
    mock_portfolios(&server, &[]);
    mock_live_strategies(&server, &["STS_LIVE"]);
    let post = server.mock(|when, then| {
        when.method(POST).path("/research/portfolios");
        then.status(202);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(
            r#"{"portfolio_code":"PF_2","candidate_strategies":["STS_PAUSED"],"rebalance_dates":["2025-01-01"],"base_market":"stock"}"#,
        )
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert!(
        json(&out.stderr)["error"]["message"]
            .as_str()
            .unwrap()
            .contains("STS_PAUSED")
    );
    post.assert_calls(0);
}

#[test]
fn mine_start_triggers_and_returns_ack() {
    let server = MockServer::start();
    let routes = mock_factor_routes(&server, &["RT_1"]);
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/miner/runs")
            .json_body(serde_json::json!({"routeCode": "RT_1"}));
        then.status(200)
            .body(r#"{"fcRunId":"fc1","status":"running","routeCode":"RT_1"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    routes.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["fcRunId"], "fc1");
    assert_eq!(v["status"], "running");
    assert_eq!(v["routeCode"], "RT_1"); // miner 触发独有 routeCode，透传别丢
}

fn mock_llm_probe_ok<'a>(server: &'a MockServer, config_id: &str) -> Mock<'a> {
    server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/llm-configs/probe")
            .json_body(serde_json::json!({"configId": config_id}));
        then.status(200).body(
            r#"{"ok":true,"message":"Claude 协议请求成功","model":"model-pro","reply":"ok","stopReason":"end_turn","inputTokens":8,"outputTokens":2}"#,
        );
    })
}

#[test]
fn mine_start_with_saved_llm_config_sends_byok() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let config_id = "1b91e8e7-84ed-4f03-99ea-97f850555a40";
    let probe = mock_llm_probe_ok(&server, config_id);
    let post = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs").json_body(
            serde_json::json!({"routeCode":"RT_1","llm":{"mode":"byok","configId":config_id}}),
        );
        then.status(200)
            .body(r#"{"fcRunId":"fc1","status":"queued","routeCode":"RT_1"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "mine",
            "start",
            "--route",
            "RT_1",
            "--llm-config",
            config_id,
            "--allow-llm-probe",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    // 预检与触发用的是同一份配置：probe 请求体匹配同一 configId，触发体带 byok。
    probe.assert_calls(1);
    post.assert_calls(1);
}

#[test]
fn mine_start_rejects_empty_llm_config_before_network() {
    let server = MockServer::start();
    let request = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1", "--llm-config", " "])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    request.assert_calls(0);
}

#[test]
fn mine_start_saved_llm_config_errors_never_fall_back() {
    for status in [400, 403, 404, 503] {
        let server = MockServer::start();
        mock_factor_routes(&server, &["RT_1"]);
        mock_llm_probe_ok(&server, "missing-config");
        let post = server.mock(|when, then| {
            when.method(POST).path("/strategy/miner/runs");
            then.status(status).body(r#"{"title":"模型配置不可用"}"#);
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args([
                "mine",
                "start",
                "--route",
                "RT_1",
                "--llm-config",
                "missing-config",
                "--allow-llm-probe",
            ])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert_eq!(json(&out.stderr)["error"]["status"], status);
        post.assert_calls(1);
    }
}

#[test]
fn mine_start_byok_without_probe_authorization_makes_zero_paid_calls() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let probe = server.mock(|when, then| {
        when.method(POST).path("/strategy/llm-configs/probe");
        then.status(200).body(r#"{"ok":true}"#);
    });
    let trigger = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    // 测试进程的 stdin 不是终端，走非交互分支：缺 --allow-llm-probe 即拒绝。
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1", "--llm-config", "cfg-1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(8));
    let err = json(&out.stderr)["error"].clone();
    assert_eq!(err["action"], "not_permitted");
    assert_eq!(err["code"], "LLM_PROBE_AUTHORIZATION_REQUIRED");
    assert_eq!(err["retryable"], false);
    assert!(
        err["remediation"]["howTo"]
            .as_str()
            .unwrap()
            .contains("--allow-llm-probe")
    );
    probe.assert_calls(0);
    trigger.assert_calls(0);
}

#[test]
fn mine_start_byok_probe_failure_blocks_trigger() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let probe = server.mock(|when, then| {
        when.method(POST).path("/strategy/llm-configs/probe");
        then.status(200).body(
            r#"{"ok":false,"code":"LLM_CONNECTIVITY_FAILED","message":"模型连接失败：401 invalid api key"}"#,
        );
    });
    let trigger = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "mine",
            "start",
            "--route",
            "RT_1",
            "--llm-config",
            "cfg-1",
            "--allow-llm-probe",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = json(&out.stderr)["error"].clone();
    assert_eq!(err["code"], "LLM_CONNECTIVITY_FAILED");
    assert!(err["message"].as_str().unwrap().contains("401"));
    probe.assert_calls(1);
    trigger.assert_calls(0);
}

#[test]
fn mine_start_byok_probe_http_error_keeps_existing_classification() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let probe = server.mock(|when, then| {
        when.method(POST).path("/strategy/llm-configs/probe");
        then.status(500).body(r#"{"title":"upstream unavailable"}"#);
    });
    let trigger = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "mine",
            "start",
            "--route",
            "RT_1",
            "--llm-config",
            "cfg-1",
            "--allow-llm-probe",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    // 挖掘任务尚未创建、无状态可查证，5xx 是 retry_later(5) 而非 check_existing(7)。
    assert_eq!(out.status.code(), Some(5));
    probe.assert_calls(1);
    trigger.assert_calls(0);
}

#[test]
fn mine_start_byok_probe_unknown_response_is_internal_and_blocks_trigger() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let probe = server.mock(|when, then| {
        when.method(POST).path("/strategy/llm-configs/probe");
        then.status(200).body(r#"{"something":"else"}"#);
    });
    let trigger = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "mine",
            "start",
            "--route",
            "RT_1",
            "--llm-config",
            "cfg-1",
            "--allow-llm-probe",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    probe.assert_calls(1);
    trigger.assert_calls(0);
}

#[test]
fn mine_start_platform_model_never_probes_llm_config() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let probe = server.mock(|when, then| {
        when.method(POST).path("/strategy/llm-configs/probe");
        then.status(200);
    });
    let post = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/miner/runs")
            .json_body(serde_json::json!({"routeCode":"RT_1"}));
        then.status(200)
            .body(r#"{"fcRunId":"fc1","status":"running","routeCode":"RT_1"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    post.assert_calls(1);
    probe.assert_calls(0);
}

#[test]
fn mine_start_help_explains_llm_config_and_fees() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.contains("--llm-config"));
    assert!(help.contains("--allow-llm-probe"));
    assert!(help.contains("平台模型"));
    assert!(help.contains("挖掘费"));
    assert!(help.contains("探测"));
}

#[test]
fn mine_start_rejects_unknown_route_before_paid_request() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_VALID"]);
    let post = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_BAD"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    post.assert_calls(0);
}

#[test]
fn mine_start_409_is_exit_7_check_existing_and_not_retried() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(409)
            .body(r#"{"status":409,"title":"该路线正在执行中"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    m.assert_calls(1); // 写不自动重试：只调一次
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "check_existing");
    assert_eq!(v["error"]["status"], 409);
}

#[test]
fn explore_start_402_is_exit_4_giveup_with_topup_remediation() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    mock_problem(&server, "PRB_1");
    server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/explore")
            .json_body(serde_json::json!({"problemCode": "PRB_1", "routeCode": "RT_1"}));
        then.status(402)
            .body(r#"{"status":402,"title":"余额不足"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "start", "--problem", "PRB_1", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(4));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "give_up");
    assert_eq!(v["error"]["status"], 402);
    assert!(v["error"]["remediation"]["howTo"].is_string());
}

#[test]
fn explore_start_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    mock_problem(&server, "PRB_1");
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/explore");
        then.status(503)
            .body(r#"{"status":503,"title":"后端未就绪"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "start", "--problem", "PRB_1", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    // 关键：503 虽 retry_later，但写路径不进 with_retry → 只调一次
    m.assert_calls(1);
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
}

#[test]
fn explore_start_rejects_unknown_problem_before_paid_request() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    server.mock(|when, then| {
        when.method(GET).path("/research/problems/PRB_BAD");
        then.status(404)
            .body(r#"{"code":40400,"msg":"problem not found","data":null}"#);
    });
    let post = server.mock(|when, then| {
        when.method(POST).path("/strategy/explore");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "explore",
            "start",
            "--problem",
            "PRB_BAD",
            "--route",
            "RT_1",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    post.assert_calls(0);
}

#[test]
fn explore_poll_rate_limited_retries_three_times() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/explore/poll");
        then.status(429)
            .body(r#"{"status":429,"title":"限流","errorCode":"RATE_LIMITED"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "poll", "fc1", "fc2"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    // 关键：poll 是读、幂等，进 with_retry → 1 原始 + 2 重试（与写路径对照）
    m.assert_calls(3);
}

#[test]
fn explore_poll_sends_runids_body() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/explore/poll")
            .json_body(serde_json::json!({"runIds": ["fc1", "fc2"]}));
        then.status(200).body(
            r#"[{"fcRunId":"fc1","status":"running","percent":42,"step":"mining","done":false,"ok":false}]"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "poll", "fc1", "fc2"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v[0]["fcRunId"], "fc1");
    assert_eq!(v[0]["percent"], 42);
    assert_eq!(v[0]["step"], "mining");
}

#[test]
fn explore_get_progress_passthrough() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/strategy/explore/fc1");
        then.status(200).body(
            r#"{"fcRunId":"fc1","status":"running","statusText":"执行中","done":false,"ok":false,"percent":42,"step":"mining","message":"跑第2步","createdAt":"2026-07-20T11:24:52+00:00"}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "get", "fc1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["fcRunId"], "fc1");
    assert_eq!(v["percent"], 42);
    // explore-get 无 routeCode：不应凭空造出 null 字段
    assert!(v.get("routeCode").is_none());
}

#[test]
fn explore_runs_pagination() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/strategy/explore/runs")
            .query_param("status", "active")
            .query_param("page", "1")
            .query_param("size", "5");
        then.status(200).body(
            r#"{"page":1,"size":5,"total":1,"items":[{"fcRunId":"fc1","routeCode":"RT_1","status":"running","statusText":"执行中","done":false,"ok":false,"errorCode":null,"errorMessage":null,"resultPath":null,"createdAt":"2026-07-20T11:24:52+00:00","finishedAt":null}]}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["explore", "runs", "--status", "active"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["total"], 1);
    assert_eq!(v["items"][0]["fcRunId"], "fc1");
}

#[test]
fn adopted_routes_returns_array() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/strategy/routes/adopted");
        then.status(200)
            .body(r#"[{"routeCode":"RT_1","name":"放量突破后的短期动量"}]"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "adopted"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v[0]["routeCode"], "RT_1");
    assert_eq!(v[0]["name"], "放量突破后的短期动量");
}

#[test]
fn mine_poll_over_100_ids_is_exit_2_before_network() {
    let cfg = config_with_token("sk_test");
    let mut args: Vec<String> = vec!["mine".into(), "poll".into()];
    args.extend((0..101).map(|i| format!("fc{i}")));
    let out = skz(&cfg).args(&args).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

// ── 写路径不重试 ─────────────────────────────────────────────────
// 关键不变量：所有触发/创建（扣费、非幂等）即使遇 retryable 503 也**只调一次**。
// 用 503（retry_later）而非 409（check_existing 本就不重试）才真正证明“绕开 with_retry”。

#[test]
fn mine_start_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(503)
            .body(r#"{"status":503,"title":"后端未就绪"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1); // 触发绝不自动重试
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
}

#[test]
fn route_create_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/routes");
        then.status(503)
            .body(r#"{"status":503,"title":"后端未就绪"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1); // 创建非幂等，绝不自动重试
}

#[test]
fn problem_create_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(503)
            .body(r#"{"status":503,"title":"后端未就绪"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1);
}

#[test]
fn write_transport_error_is_outcome_unknown_with_verify_hint() {
    // 真机实测：/strategy/* 的落库写会 30s 超时。写超时**结果未知**（可能已落库），
    // 盲重试会重复扣费/建重复资源 → 必须标 retryable:false 并给出查证命令。
    // 打一个没人监听的 loopback 端口 → 连接被拒，走 Error::Network 分支。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["route", "create"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59917")
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    // exit 7 check_existing，不是 5——契约要求 agent「照 action 分支」，
    // 而 retry_later 的字面意思就是重发；写超时必须导向「先查证」。
    assert_eq!(out.status.code(), Some(7));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["kind"], "network");
    assert_eq!(v["error"]["action"], "check_existing");
    // action 与 retryable 必须一致，不能自相矛盾（真机评测暴露过）
    assert_eq!(v["error"]["retryable"], false);
    assert_eq!(
        v["error"]["remediation"]["verifyWith"],
        "skz factor-routes list"
    );
}

#[test]
fn read_transport_error_stays_retryable() {
    // 对照：读超时结果是确定的（没拿到数据），重来一次即可 → 仍标 retryable:true。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", "http://127.0.0.1:59918")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    assert_eq!(json(&out.stderr)["error"]["retryable"], true);
}

#[test]
fn portfolio_create_preflight_network_error_is_retryable() {
    // 预检读都没成功时，CLI 可以确定付费 POST 尚未发生，因此仍可安全重试整条命令。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "create"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59919")
        .write_stdin(r#"{"portfolio_code":"PF_1","candidate_strategies":["STS_1"],"rebalance_dates":["2025-01-01"],"base_market":"stock"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "retry_later");
    assert_eq!(v["error"]["retryable"], true);
}

#[test]
fn experiment_delete_write_network_error_verifies_candidate_list() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "delete", "E1", "TS_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59920")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "check_existing");
    assert_eq!(v["error"]["retryable"], false);
    assert_eq!(
        v["error"]["remediation"]["verifyWith"],
        "skz experiment strategies <id>"
    );
}

#[test]
fn platform_research_errors_are_structured_exit_2_fix_params() {
    // 真机暴露：problem create 缺必需时间段，C# 把 Rust 的 {code:42201} 原样透传，
    // 既要按数值 code 分类成 fix_params，也要保留 code/msg，不能退化成一整段原始 JSON。
    for (status, body, expected_code, expected_message) in [
        (
            422u16,
            r#"{"code":42201,"msg":"validation failed: 缺少必需时间段: 训练集A段","data":null}"#,
            "42201",
            "validation failed: 缺少必需时间段: 训练集A段",
        ),
        (
            404,
            r#"{"code":40400,"msg":"数据不存在或尚未生成","data":null}"#,
            "40400",
            "数据不存在或尚未生成",
        ),
    ] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/strategy/problems");
            then.status(status).body(body);
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["problem", "create"])
            .env("SKZ_BASE_URL", server.base_url())
            .write_stdin(r#"{"name":"x"}"#)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "status {status} 应为 exit 2");
        let error = json(&out.stderr);
        assert_eq!(error["error"]["action"], "fix_params");
        assert_eq!(error["error"]["code"], expected_code);
        assert_eq!(error["error"]["message"], expected_message);
        m.assert_calls(1); // 写不重试
    }
}

// ── 读路径（含 POST poll）会重试；mine poll 与 explore poll 对称 ─────────────

#[test]
fn mine_poll_rate_limited_retries_three_times() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/poll");
        then.status(429)
            .body(r#"{"status":429,"title":"限流","errorCode":"RATE_LIMITED"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "poll", "fc1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(3); // poll 是读、幂等，进 with_retry
}

#[test]
fn mine_poll_sends_runids_body() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/miner/poll")
            .json_body(serde_json::json!({"runIds": ["fc1", "fc2"]}));
        then.status(200)
            .body(r#"[{"fcRunId":"fc1","status":"running","done":false,"ok":false}]"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mine", "poll", "fc1", "fc2"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)[0]["fcRunId"], "fc1");
}

// ── 写端点的 scope 不足 → fix_auth ────────────────────────────────

#[test]
fn mine_start_insufficient_scope_is_exit_3_fix_auth() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    server.mock(|when, then| {
        when.method(POST).path("/strategy/miner/runs");
        then.status(403)
            .body(r#"{"status":403,"title":"缺少 scope","errorCode":"INSUFFICIENT_SCOPE"}"#);
    });
    let cfg = config_with_token("sk_readonly");
    let out = skz(&cfg)
        .args(["mine", "start", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_auth");
    assert_eq!(v["error"]["code"], "INSUFFICIENT_SCOPE");
}

// ── explore start 可选会话字段透传 ────────────────────────────────

#[test]
fn explore_start_passes_conversation_and_tool_call_ids() {
    let server = MockServer::start();
    mock_factor_routes(&server, &["RT_1"]);
    mock_problem(&server, "PRB_1");
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/explore")
            .json_body(serde_json::json!({
                "problemCode": "PRB_1",
                "routeCode": "RT_1",
                "conversationId": "conv1",
                "toolCallId": "tc1"
            }));
        then.status(200)
            .body(r#"{"fcRunId":"fc1","status":"running"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "explore",
            "start",
            "--problem",
            "PRB_1",
            "--route",
            "RT_1",
            "--conversation-id",
            "conv1",
            "--tool-call-id",
            "tc1",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert(); // json_body 精确匹配：字段名/值错了这里就挂
    assert!(out.status.success());
}

// ── problem 信封：code==0 但 problemCode 缺失/空 → 非成功包 exit 6 ─────────

#[test]
fn problem_create_code0_but_missing_problemcode_is_exit_6() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200).body(r#"{"code":0,"msg":"ok","data":{}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
    assert_eq!(json(&out.stderr)["error"]["action"], "internal");
}

#[test]
fn problem_create_blank_problemcode_is_exit_6() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(POST).path("/strategy/problems");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":""}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(r#"{"name":"x"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(6));
}

// ── 无 errorCode 的裸 status（网关/代理）也要归到正确动作，不掉 internal ───────

#[test]
fn bare_401_without_errorcode_is_exit_3_fix_auth() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET);
        then.status(401).body("Unauthorized"); // 非 JSON、无 errorCode
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["markets"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    m.assert_calls(1); // fix_auth 不重试
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_auth");
}

#[test]
fn bare_429_without_errorcode_is_exit_5_retry_later() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET);
        then.status(429).body(r#"{"message":"slow down"}"#); // 无 errorCode
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["markets"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(3); // 归 retry_later → 有限重试
}

// ── token 不泄露：真 token 在场时，API 错误的 stderr 里不得出现它 ─────────────

#[test]
fn token_not_leaked_on_api_error() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET);
        then.status(401)
            .body(r#"{"status":401,"title":"Key 无效","errorCode":"INVALID_API_KEY"}"#);
    });
    let cfg = config_with_token("sk_super_secret_123");
    let out = skz(&cfg)
        .args(["markets"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        !stderr.contains("sk_super_secret_123"),
        "token leaked to stderr"
    );
    assert!(
        !stdout.contains("sk_super_secret_123"),
        "token leaked to stdout"
    );
}

// ── research 信封（/research/*，{code,msg,data}；业务错多数非 2xx，少数 200+code）──

#[test]
fn whoami_unwraps_research_envelope() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/whoami");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"user_id":"u1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["whoami"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    // stdout 是拆封后的 data，不含 code/msg
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "{\"user_id\":\"u1\"}\n"
    );
}

#[test]
fn research_read_notready_42201_retries_then_exit_5() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/whoami");
        then.status(422)
            .body(r#"{"code":42201,"msg":"数据尚未就绪，请稍后重试"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["whoami"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
    assert_eq!(json(&out.stderr)["error"]["code"], "42201");
    m.assert_calls(3); // 读命令 42201=NotReady → 重试满 3 次
}

/// 研究后端少数读接口会 HTTP 200 + 业务码 42201（experiments/{id} 产物未就绪）。
/// 必须走 Error::Research → retry_later，不能再当 2xx 协议异常 internal。
#[test]
fn experiment_get_http_200_business_42201_retries_then_exit_5() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/experiments/NO_SUCH_RUN");
        then.status(200)
            .body(r#"{"code":42201,"msg":"数据尚未就绪，请稍后重试","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "get", "NO_SUCH_RUN"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let err = json(&out.stderr)["error"].clone();
    assert_eq!(err["action"], "retry_later");
    assert_eq!(err["code"], "42201");
    assert_eq!(err["message"], "数据尚未就绪，请稍后重试");
    m.assert_calls(3);
}

#[test]
fn experiment_list_preserves_errors_total_elapsed_and_reviewable_count() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/experiments");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"dataset":"stock","description":"d","elapsed_s":3.2,"errors":["one failed backtest"],"failed":1,"freq":"日线","id":"E1","n_backtests":12,"n_strategies":20,"pass_rate":0.1666666667,"passed":2,"problem_code":"P1","problem_name":"p","problem_type":"TimeSeriesProblem","route":"R1","run_at":"2026-08-13T00:00:00Z","scanned":12,"skipped":0,"status":"completed","strategy_count":1,"symbols_count":3,"total_elapsed":87.5}],"total":1}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "list"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert!(out.status.success());
    m.assert();
    let item = &json(&out.stdout)["items"][0];
    assert_eq!(item["errors"], serde_json::json!(["one failed backtest"]));
    assert_eq!(item["total_elapsed"], 87.5);
    assert_eq!(item["strategy_count"], 1);
    assert_eq!(item["n_backtests"], 12);
}

#[test]
fn experiment_list_accepts_null_optional_runtime_fields() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/experiments");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"dataset":null,"description":null,"elapsed_s":null,"errors":null,"failed":null,"freq":null,"id":"E1","n_backtests":null,"n_strategies":null,"pass_rate":null,"passed":null,"problem_code":null,"problem_name":null,"problem_type":null,"route":null,"run_at":null,"scanned":null,"skipped":null,"status":null,"strategy_count":0,"symbols_count":0,"total_elapsed":null}],"total":1}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "list"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert!(out.status.success());
    let item = &json(&out.stdout)["items"][0];
    assert!(item["errors"].is_null());
    assert!(item["total_elapsed"].is_null());
}

#[test]
fn research_read_404_40400_is_exit_2_fix_params() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/whoami");
        then.status(404)
            .body(r#"{"code":40400,"msg":"资源不存在"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["whoami"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    m.assert_calls(1); // 非 retry，不重试
}

#[test]
fn research_409_40901_is_exit_7_check_existing() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/whoami");
        then.status(409).body(r#"{"code":40901,"msg":"已在进行"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["whoami"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(json(&out.stderr)["error"]["action"], "check_existing");
}

#[test]
fn research_read_40909_is_exit_5_and_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/strategies");
        then.status(409)
            .body(r#"{"code":40909,"msg":"工作区正在初始化，请稍后重试","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "list"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    let body = json(&out.stderr);
    assert_eq!(body["error"]["action"], "retry_later");
    assert_eq!(body["error"]["retryable"], true);
    assert_eq!(body["error"]["code"], "40909");
    m.assert_calls(3);
}

#[test]
fn research_insufficient_scope_falls_back_to_platform_exit_3() {
    // /research/* 上的 scope 错误来自 C# 网关的平台信封（非 research 信封），须回落归 fix_auth。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/whoami");
        then.status(403)
            .body(r#"{"status":403,"title":"缺少 scope","errorCode":"INSUFFICIENT_SCOPE"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["whoami"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_auth");
    assert_eq!(json(&out.stderr)["error"]["code"], "INSUFFICIENT_SCOPE");
}

// ── 因子管理册（/research/factors*, /research/mining*）────────────────────────

#[test]
fn factor_summary_unwraps_research_envelope() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/factors/summary");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"total_routes":2,"total_factors":37,"deleted_factors":1,"total_evaluations":100,"engine_distribution":[],"route_distribution":[],"tag_distribution":[],"generated_at":null}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "summary"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["total_factors"], 37);
    assert!(v.get("code").is_none()); // 已拆封
}

#[test]
fn factor_summary_uses_latest_top_factor_shape() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/factors/summary");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"total_routes":1,"total_factors":1,"deleted_factors":0,"total_evaluations":1,"engine_distribution":[],"route_distribution":[{"route_code":"RT_1","route_name":"路线","engine":"TSA","factor_count":1,"total":1,"avg_sharpe":1.2,"top_factors":[{"factor_name":"TSA_1","sharpe":1.2}]}],"tag_distribution":[],"generated_at":null}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "summary"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let top = &json(&out.stdout)["route_distribution"][0]["top_factors"][0];
    assert_eq!(top["sharpe"], 1.2);
    assert!(top.get("annual_return").is_none());
}

#[test]
fn factor_get_uses_compact_evaluations() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/factors/TSA_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"factor_name":"TSA_1","factor_code":"x","compute_engine":"TSA","engine_full":"TimeSeriesAstEngine","description":"d","creator":null,"create_time":"2026-08-11T00:00:00Z","route":"RT_1","route_name":"路线","is_deleted":false,"delete_reason":null,"tags":[],"evaluations":[{"problem":"P1","method":"M1","status":"ok","sharpe":1.1,"calmar":0.7}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "get", "TSA_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let evaluation = &json(&out.stdout)["evaluations"][0];
    assert_eq!(evaluation["calmar"], 0.7);
    assert!(evaluation.get("segments").is_none());
}

#[test]
fn factor_list_sends_query_params() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/factors")
            .query_param("page", "2")
            .query_param("page_size", "10")
            .query_param("route", "RT_1")
            .query_param("include_deleted", "true");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[],"total":0,"page":2,"page_size":10,"sampled":0}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "factor",
            "list",
            "--route",
            "RT_1",
            "--include-deleted",
            "--page",
            "2",
            "--page-size",
            "10",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["page"], 2);
}

#[test]
fn mining_runs_maps_route_to_route_code_query() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/mining/runs")
            .query_param("route_code", "RT_1");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"items":[],"total":0}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "runs", "--route", "RT_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
}

#[test]
fn mining_delete_run_sends_delete_without_force_by_default() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE).path("/research/mining/runs/RUN_1");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"run_id":"RUN_1","deleted":true}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "delete-run", "RUN_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    let body = json(&out.stdout);
    assert_eq!(body["run_id"], "RUN_1");
    assert_eq!(body["deleted"], true);
}

#[test]
fn mining_delete_run_sends_force_only_when_requested() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/mining/runs/RUN_1")
            .query_param("force", "true");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"run_id":"RUN_1","deleted":true}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "delete-run", "RUN_1", "--force"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
}

#[test]
fn mining_delete_run_soft_guardrail_has_run_specific_remediation() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(DELETE).path("/research/mining/runs/RUN_1");
        then.status(409)
            .body(r#"{"code":40906,"msg":"run directory was written recently","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "delete-run", "RUN_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let error = &json(&out.stderr)["error"];
    assert_eq!(error["action"], "check_existing");
    let remediation = error["remediation"].to_string();
    assert!(remediation.contains("skz mining runs"));
    assert!(!remediation.contains("factor-routes"));
    assert!(!remediation.contains("experiment list"));
}

#[test]
fn mining_delete_run_network_error_requires_read_back() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "delete-run", "RUN_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59935")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let error = &json(&out.stderr)["error"];
    assert_eq!(error["retryable"], false);
    assert_eq!(error["remediation"]["verifyWith"], "skz mining runs");
}

#[test]
fn mining_overview_uses_evaluate_methods_array() {
    let server = MockServer::start();
    mock_mining_overview(&server, "RUN_1", &[]);
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "overview", "RUN_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let kpi = &json(&out.stdout)["kpi"];
    assert_eq!(kpi["evaluate_methods"], serde_json::json!(["x"]));
    assert!(kpi.get("evaluate_method").is_none());
}

#[test]
fn mining_factors_preserves_median_calmar() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/mining/RUN_1/factors");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"agg":{"best_problem":"P1","best_sharpe":1.2,"mean_sharpe":0.8,"median_sharpe":0.7,"median_calmar":0.6,"pos_sharpe_ratio":0.75,"problem_count":4},"compute_engine":"TSA","create_time":"2026-08-11T00:00:00Z","description":"d","eval_count":8,"factor_code":"x","factor_name":"TSA_1","metrics":{"夏普比率":0.8,"卡玛比率":0.6},"problem_count":4}],"page":1,"page_size":5,"total":1}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "factors", "RUN_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["items"][0]["agg"]["median_calmar"], 0.6);
}

#[test]
fn research_retry_after_header_is_preserved() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/factors/summary");
        then.status(429)
            .header("Retry-After", "0")
            .body(r#"{"code":42901,"msg":"请求过多"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "summary"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(3);
    assert_eq!(json(&out.stderr)["error"]["retryAfterMs"], 0);
}

#[test]
fn factor_delete_sends_reason_body() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factors/TSA_1")
            .json_body(serde_json::json!({"reason":"逻辑不成立"}));
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"factor_name":"TSA_1","is_deleted":true}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "delete", "TSA_1", "--reason", "逻辑不成立"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["is_deleted"], true);
}

#[test]
fn factor_delete_batch_preserves_per_item_results_and_input_order() {
    for failed_count in 0..=2 {
        let server = MockServer::start();
        let items: Vec<_> = ["FT_2", "FT_1"]
            .iter()
            .enumerate()
            .map(|(i, name)| {
                let success = i >= failed_count;
                serde_json::json!({"factor_name": name, "success": success,
                "code": if success { 0 } else { 40400 },
                "msg": if success { "已软删除" } else { "不存在" }})
            })
            .collect();
        let data = serde_json::json!({"items": items,
            "succeeded_count": 2 - failed_count, "failed_count": failed_count});
        let m = server.mock(|when, then| {
            when.method(DELETE).path("/research/factors").json_body(
                serde_json::json!({"factor_names":["FT_2","FT_1","FT_2"],"reason":"重复"}),
            );
            then.status(200)
                .json_body(serde_json::json!({"code":0,"msg":"ok","data":data}));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["factor", "delete-batch"])
            .write_stdin(r#"{"factor_names":["FT_2","FT_1","FT_2"],"reason":"重复"}"#)
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stderr.is_empty());
        assert_eq!(json(&out.stdout), data);
        m.assert_calls(1);
    }
}

#[test]
fn factor_delete_batch_accepts_max_size_and_defaults_reason() {
    let server = MockServer::start();
    let names = vec!["FT_1"; 1000];
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factors")
            .json_body(serde_json::json!({"factor_names":names,"reason":""}));
        then.status(200)
            .json_body(serde_json::json!({"code":0,"msg":"ok","data":{
            "items":[{"factor_name":"FT_1","success":true,"code":0,"msg":"已软删除"}],
            "succeeded_count":1,"failed_count":0}}));
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "delete-batch"])
        .write_stdin(serde_json::json!({"factor_names":names}).to_string())
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["succeeded_count"], 1);
    m.assert_calls(1);
}

#[test]
fn factor_delete_batch_invalid_input_never_sends_request() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.any_request();
        then.status(500);
    });
    let cfg = config_with_token("sk_test");
    let mut invalid: Vec<String> = [
        "",
        "{",
        "[]",
        "{}",
        r#"{"factor_names":[]}"#,
        r#"{"factor_names":"FT_1"}"#,
        r#"{"factor_names":[1]}"#,
        r#"{"factor_names":["FT_1"],"reason":null}"#,
        r#"{"factor_names":["FT_1"],"reason":1}"#,
    ]
    .into_iter()
    .map(String::from)
    .collect();
    invalid.push(serde_json::json!({"factor_names":vec!["FT_1"; 1001]}).to_string());
    for input in invalid {
        let out = skz(&cfg)
            .args(["factor", "delete-batch"])
            .write_stdin(input.clone())
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{input}");
        assert!(out.stdout.is_empty());
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    }
    m.assert_calls(0);
}

#[test]
fn factor_delete_batch_http_errors_are_not_retried() {
    for (status, code, exit) in [
        (400, 40000, 2),
        (404, 40400, 2),
        (409, 40901, 7),
        (503, 50301, 5),
    ] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(DELETE).path("/research/factors");
            then.status(status)
                .json_body(serde_json::json!({"code":code,"msg":"error"}));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["factor", "delete-batch"])
            .write_stdin(r#"{"factor_names":["FT_1"]}"#)
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(exit));
        assert!(out.stdout.is_empty());
        m.assert_calls(1);
    }
}

#[test]
fn factor_delete_batch_network_error_requires_read_back() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "delete-batch"])
        .write_stdin(r#"{"factor_names":["FT_1"]}"#)
        .env("SKZ_BASE_URL", "http://127.0.0.1:59935")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let error = &json(&out.stderr)["error"];
    assert_eq!(error["action"], "check_existing");
    assert_eq!(error["retryable"], false);
    assert_eq!(
        error["remediation"]["verifyWith"],
        "skz factor get <factor_name>"
    );
}

#[test]
fn experiment_get_preserves_remaining_counts_separately_from_snapshot() {
    for counts in [None, Some((0, 0, 0)), Some((5, 3, 2))] {
        let server = MockServer::start();
        let mut overview = serde_json::json!({"scanned":20,"passed":12,"failed":8,"pass_rate":0.6});
        if let Some((total, passed, failed)) = counts {
            overview["remaining_count"] = total.into();
            overview["remaining_passed"] = passed.into();
            overview["remaining_failed"] = failed.into();
        }
        let m = server.mock(|when, then| {
            when.method(GET).path("/research/experiments/EXP_1");
            then.status(200)
                .json_body(serde_json::json!({"code":0,"msg":"ok","data":{"overview":overview}}));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["experiment", "get", "EXP_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert!(out.status.success());
        let actual = &json(&out.stdout)["overview"];
        for field in [
            "scanned",
            "passed",
            "failed",
            "pass_rate",
            "remaining_count",
            "remaining_passed",
            "remaining_failed",
        ] {
            assert!(actual.get(field).is_some());
            assert_eq!(actual[field], overview[field], "{field}");
        }
        m.assert_calls(1);
    }
}

#[test]
fn factor_delete_write_503_is_exit_5_and_not_retried() {
    // 写命令即便 action=retry_later 也不重试（不套 with_retry）。
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE).path("/research/factors/TSA_1");
        then.status(503)
            .body(r#"{"code":50301,"msg":"上游不可用"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor", "delete", "TSA_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1);
}

// ── 策略管理册（实盘读 + 状态/标签/promote 写；problem）──────────────

#[test]
fn strategy_get_converts_naive_timestamp_but_leaves_dates_alone() {
    // update_time 是后端唯一见过的「无时区标记」形状（UTC），要换算成东八区；
    // 同一条响应里的 latest_weight_date / outsample_sdt 是交易日语义，移一天就错。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"base_freq":"1D","code":"TS_1","death_time":null,"description":"d","outsample_sdt":"2024-01-01","recent_update":{"last_heartbeat":"2026-07-25T23:00:00Z","latest_weight_date":"2026-07-24"},"status":"暂停","tags":[],"update_time":"2026-07-25 17:20:41","weight_type":"w"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "get", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["update_time"], "2026-07-26T01:20:41+08:00");
    assert_eq!(
        v["recent_update"]["last_heartbeat"],
        "2026-07-26T07:00:00+08:00"
    );
    // 日期字段原样
    assert_eq!(v["recent_update"]["latest_weight_date"], "2026-07-24");
    assert_eq!(v["outsample_sdt"], "2024-01-01");
    assert!(v["death_time"].is_null());
}

#[test]
fn strategy_trades_kline_key_is_not_rewritten() {
    // kline_key 内嵌时间，但它是要原样回传给 `strategy kline` 的路径参数——
    // 一旦被时区换算改写，那根 K 线就再也查不到。Value 透传块一律不碰。
    let key = "601688.SH|2016-09-28T16:00:00|2016-11-11T16:00:00";
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1/live/trades");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"kline_key":"601688.SH|2016-09-28T16:00:00|2016-11-11T16:00:00","entry_time":"2016-09-28T16:00:00"}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "trades", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["items"][0]["kline_key"], key);
    assert_eq!(v["items"][0]["entry_time"], "2016-09-28T16:00:00");
}

#[test]
fn strategy_list_invalid_status_is_exit_2_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "list", "--status", "运行中"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_list_filters_by_route() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies")
            .query_param("page", "1")
            .query_param("page_size", "5")
            .query_param("route", "ROUTE_BETA");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[
                {"base_freq":"1d","code":"STRAT_1","description":"d","factor_route":"ROUTE_BETA",
                 "last_heartbeat":null,"latest_weight_date":null,"outsample_sdt":null,"status":"暂停","tags":[],"weight_type":"ts"}
            ],"page":1,"page_size":5,"total":1,"status_counts":{}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "list", "--route", "ROUTE_BETA"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["items"][0]["factor_route"], "ROUTE_BETA");
}

#[test]
fn strategy_trades_invalid_kind_is_exit_2_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "trades", "TS_1", "--kind", "profit"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn mining_factors_rejects_invalid_group_from_run_overview() {
    let server = MockServer::start();
    mock_mining_overview(&server, "RUN_1", &["FTS", "STS"]);
    let factors = server.mock(|when, then| {
        when.method(GET).path("/research/mining/RUN_1/factors");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "factors", "RUN_1", "--group", "problem"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let message = json(&out.stderr)["error"]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("FTS"));
    assert!(message.contains("STS"));
    factors.assert_calls(0);
}

#[test]
fn mining_factors_accepts_group_from_run_overview() {
    let server = MockServer::start();
    mock_mining_overview(&server, "RUN_1", &["FTS", "STS"]);
    let factors = server.mock(|when, then| {
        when.method(GET)
            .path("/research/mining/RUN_1/factors")
            .query_param("group", "FTS")
            .query_param("page_size", "100");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[],"page":1,"page_size":100,"total":0}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "mining",
            "factors",
            "RUN_1",
            "--group",
            "FTS",
            "--page-size",
            "100",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert!(out.status.success());
    factors.assert();
}

#[test]
fn mining_factors_page_size_over_backend_limit_is_exit_2_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["mining", "factors", "RUN_1", "--page-size", "101"])
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_status_patch_sends_body_and_unwraps() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(httpmock::Method::PATCH)
            .path("/strategy/realtime/strategies/TS_1/status")
            .json_body(serde_json::json!({"status":"实盘"}));
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":"TS_1","status":"实盘"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "status", "TS_1", "--status", "实盘"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["status"], "实盘");
}

#[test]
fn strategy_status_invalid_enum_is_exit_2_before_network() {
    // 非法枚举本地失败，不发网络（无 mock）。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "status", "TS_1", "--status", "涨停"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["kind"], "args");
}

#[test]
fn strategy_status_write_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(httpmock::Method::PATCH)
            .path("/strategy/realtime/strategies/TS_1/status");
        then.status(503)
            .body(r#"{"code":50301,"msg":"上游不可用"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "status", "TS_1", "--status", "暂停"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1); // 写不重试
}

#[test]
fn wallet_costs_is_offline_and_lists_the_fixed_catalog() {
    let cfg = TempDir::new().unwrap();
    let out = skz(&cfg)
        .args(["wallet", "costs"])
        .env("SKZ_BASE_URL", "not a URL")
        .output()
        .unwrap();

    assert!(out.status.success());
    let value = json(&out.stdout);
    assert_eq!(value["pricingSource"], "cli");
    assert_eq!(value["items"][0]["operation"], "mine");
    assert_eq!(value["items"][0]["unitPriceCent"], 3000);
    assert_eq!(value["items"][1]["unitPriceCent"], 600);
    assert_eq!(value["items"][2]["unitPriceCent"], 200);
    assert_eq!(value["items"].as_array().unwrap().len(), 5);
}

#[test]
fn wallet_balance_posts_empty_body_and_preserves_purses() {
    let server = MockServer::start();
    let wallet = server.mock(|when, then| {
        when.method(POST)
            .path("/payment/wallet/summary")
            .header("authorization", "Bearer sk_test")
            .json_body(serde_json::json!({}));
        then.status(200).body(
            r#"{"userId":36,"cash":{"accountId":4,"currency":"CNY","balanceCent":317400,"frozenCent":0,"overdraftLimitCent":1000,"availableCent":318400},"purses":[{"purseType":"grant","balanceCent":500}],"totalAvailableCent":318900}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["wallet", "balance"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();

    wallet.assert();
    assert!(out.status.success());
    let value = json(&out.stdout);
    assert_eq!(value["totalAvailableCent"], 318900);
    assert_eq!(value["purses"][0]["purseType"], "grant");
}

#[test]
fn wallet_check_uses_total_available_and_reports_shortfall() {
    let server = MockServer::start();
    let wallet = server.mock(|when, then| {
        when.method(POST).path("/payment/wallet/summary");
        then.status(200).body(
            r#"{"userId":36,"cash":{"accountId":4,"currency":"CNY","balanceCent":100,"frozenCent":0,"overdraftLimitCent":0,"availableCent":100},"purses":[{"balanceCent":300}],"totalAvailableCent":400}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["wallet", "check", "refresh", "--qty", "3"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    wallet.assert();
    assert!(out.status.success());
    let value = json(&out.stdout);
    assert_eq!(value["requiredCent"], 600);
    assert_eq!(value["availableCent"], 400);
    assert_eq!(value["affordable"], false);
    assert_eq!(value["shortfallCent"], 200);
}

#[test]
fn wallet_check_rejects_zero_qty_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["wallet", "check", "refresh", "--qty", "0"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn wallet_check_rejects_free_save_operation_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["wallet", "check", "save", "--qty", "1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_refresh_deduplicates_valid_targets_and_unwraps_status() {
    let server = MockServer::start();
    let preflight = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies")
            .query_param("page", "1")
            .query_param("page_size", "1000");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"base_freq":"1d","code":"S1","description":"d","last_heartbeat":null,"latest_weight_date":null,"outsample_sdt":null,"status":"实盘","tags":[],"weight_type":"ts"},{"base_freq":"1d","code":"S2","description":"d","last_heartbeat":null,"latest_weight_date":null,"outsample_sdt":null,"status":"暂停","tags":[],"weight_type":"ts"}],"page":1,"page_size":1000,"total":2,"status_counts":{}}}"#,
        );
    });
    let refresh = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/realtime/strategies/refresh")
            .json_body(serde_json::json!({"strategies":["S1","S2"]}));
        then.status(202).body(
            r#"{"code":0,"msg":"更新已开始","data":{"runId":"run-1","status":"running","strategyCount":2,"startedAt":"2026-09-03T01:00:00Z","finishedAt":null,"message":"正在更新 2 个策略"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "refresh", "S1", "S2", "S1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    preflight.assert();
    refresh.assert_calls(1);
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["strategyCount"], 2);
    assert_eq!(json(&out.stdout)["startedAt"], "2026-09-03T09:00:00+08:00");
}

#[test]
fn strategy_refresh_rejects_missing_or_discarded_targets_before_write() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"base_freq":"1d","code":"OLD","description":"d","last_heartbeat":null,"latest_weight_date":null,"outsample_sdt":null,"status":"废弃","tags":[],"weight_type":"ts"}],"page":1,"page_size":1000,"total":1,"status_counts":{}}}"#,
        );
    });
    let refresh = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/realtime/strategies/refresh");
        then.status(202);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "refresh", "OLD", "MISSING"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    let message = json(&out.stderr)["error"]["message"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(message.contains("OLD(废弃)"));
    assert!(message.contains("MISSING(不存在)"));
    refresh.assert_calls(0);
}

#[test]
fn strategy_refresh_active_is_readlike_and_unwraps_null() {
    let server = MockServer::start();
    let active = server.mock(|when, then| {
        when.method(GET)
            .path("/strategy/realtime/strategies/refresh/active");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "refresh-active"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();

    active.assert();
    assert!(out.status.success());
    assert!(json(&out.stdout).is_null());
}

#[test]
fn strategy_tag_rm_percent_encodes_path_segments_and_sends_no_body() {
    let server = MockServer::start();
    let tag = "废弃:过拟合/50%";
    let m = server.mock(|when, then| {
        when.method(DELETE).path(
            "/research/strategies/TS_1/tags/%E5%BA%9F%E5%BC%83:%E8%BF%87%E6%8B%9F%E5%90%88%2F50%25",
        );
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":"TS_1","tag":"废弃:过拟合/50%"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "tag-rm", "TS_1", tag])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["tag"], tag);
}

#[test]
fn experiment_delete_strategy_sends_delete_and_unwraps() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/experiments/E1/strategies/TS_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"experiment_id":"E1","strategy_code":"TS_1","deleted":true}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "delete", "E1", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    let body = json(&out.stdout);
    assert_eq!(body["experiment_id"], "E1");
    assert_eq!(body["strategy_code"], "TS_1");
    assert_eq!(body["deleted"], true);
}

#[test]
fn experiment_delete_strategy_write_503_is_exit_5_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/experiments/E1/strategies/TS_1");
        then.status(503)
            .body(r#"{"code":50301,"msg":"上游不可用"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "delete", "E1", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    m.assert_calls(1);
}

#[test]
fn promote_start_posts_empty_body_and_not_retried() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/experiments/E1/strategies/TS_1/promote")
            // 不传 --memo 时请求体必须逐字还是 `{}`，不能发 `{"memo":null}`——
            // 后端加 memo 字段前后的请求体要完全一致，否则老部署会拿到不认识的键。
            .json_body(serde_json::json!({}));
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"promotion_id":"P1","experiment_id":"E1","strategy_code":"TS_1","status":"running","phase":"realtime_running","registered":true,"lifecycle":null,"realtime":null,"error":null,"created_at":"2026-07-24T00:00:00Z","updated_at":"2026-07-24T00:00:00Z"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["promote", "start", "E1", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["status"], "running");
}

#[test]
fn promote_start_sends_memo_when_given() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/experiments/E1/strategies/TS_1/promote")
            .json_body(serde_json::json!({"memo":"入库理由：样本外夏普 1.8"}));
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"promotion_id":"P1","experiment_id":"E1","strategy_code":"TS_1","status":"running","phase":"realtime_running","registered":true,"lifecycle":null,"realtime":null,"error":null,"created_at":"2026-07-24T00:00:00Z","updated_at":"2026-07-24T00:00:00Z"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "promote",
            "start",
            "E1",
            "TS_1",
            "--memo",
            "入库理由：样本外夏普 1.8",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
}

#[test]
fn promote_get_accepts_queue_phases_and_terminal_statuses() {
    for (phase, status) in [
        ("queued", "running"),
        ("dispatching", "running"),
        ("realtime_running", "running"),
        ("done", "succeeded"),
        ("done", "failed"),
    ] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/research/promotions/P1");
            then.status(200).body(format!(
                r#"{{"code":0,"msg":"ok","data":{{"promotion_id":"P1","experiment_id":"E1","strategy_code":"TS_1","status":"{status}","phase":"{phase}","registered":true,"lifecycle":null,"realtime":null,"error":null,"created_at":"2026-07-24T00:00:00Z","updated_at":"2026-07-24T00:00:00Z"}}}}"#
            ));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["promote", "get", "P1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert();
        assert!(out.status.success(), "{phase}/{status}");
        assert_eq!(json(&out.stdout)["phase"], phase);
        assert_eq!(json(&out.stdout)["status"], status);
    }
}

#[test]
fn promote_queue_and_store_errors_are_retry_later_without_write_retry() {
    for (http_status, code) in [(429, 42905), (503, 50301)] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST);
            then.status(http_status)
                .body(format!(r#"{{"code":{code},"msg":"暂不可用","data":null}}"#));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["promote", "start", "E1", "TS_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert_calls(1);
        assert_eq!(out.status.code(), Some(5));
        let body = json(&out.stderr);
        assert_eq!(body["error"]["action"], "retry_later");
        assert_eq!(body["error"]["retryable"], true);
    }
}

#[test]
fn promote_start_rejects_blank_memo_before_network() {
    // 空白 --memo 发上去后端会当没传，agent 却以为写成功了——静默无操作比报错难查，
    // 所以本地就拦掉（且不发网络：没有 mock 也不该有请求）。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["promote", "start", "E1", "TS_1", "--memo", "   "])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59931")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

/// 一份最小但完整的策略定义（七个必需字段齐全），JSON 形态。
/// `problem.suffix` 故意是 null——`strategy definition` 的真实输出里就有，
/// 它是 TOML 表示不了的那个值，必须被剥掉才转得过去。
fn minimal_definition_json() -> serde_json::Value {
    serde_json::json!({
        "factors": [{"factor_name":"F1","factor_code":"$close","compute_engine":"E","route":"r1"}],
        "model_config": {"model":"TS003","name":"TS003","kwargs":{}},
        "post_process": "WEIGHT",
        "problem": {"code":"P1","freq":"1D","problem_type":"ts","suffix": null},
        "route": "r1",
        "runtime": {"update_mode":"auto"},
        "strategy": "STS_1D_NEW"
    })
}

/// httpmock 0.8 没有「取回已收请求」的接口，只能靠 `is_true` 匹配器在服务端线程里
/// 顺手把 body 抄一份出来（匹配器恒真，断言留到测试线程做，失败信息才有用）。
fn capture_body() -> (
    std::sync::Arc<std::sync::Mutex<Option<String>>>,
    impl Fn(&httpmock::prelude::HttpMockRequest) -> bool + Send + Sync + 'static,
) {
    let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
    let w = slot.clone();
    (slot, move |req: &httpmock::prelude::HttpMockRequest| {
        *w.lock().unwrap() = Some(req.body_string());
        true
    })
}

#[test]
fn strategy_register_converts_json_to_toml() {
    let server = MockServer::start();
    let (body, cap) = capture_body();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/strategy-imports")
            .is_true(cap);
        then.status(200).body(r#"{"code":0,"msg":"ok","data":{"total":1,"inserted":1,"existing":0,"items":[{"strategy_code":"STS_1D_NEW","inserted":true,"lifecycle":"暂停","toml_sha256":"abc"}]}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(minimal_definition_json().to_string())
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    let result = json(&out.stdout);
    assert_eq!(result["total"], 1);
    assert_eq!(result["inserted"], 1);
    assert_eq!(result["existing"], 0);
    assert_eq!(result["items"][0]["strategy_code"], "STS_1D_NEW");

    // 发出去的必须是 TOML 文本（不是 JSON 透传），且 null 已被剥掉——
    // 不剥的话 toml::to_string 会直接报 unsupported unit type。
    let sent: serde_json::Value =
        serde_json::from_str(body.lock().unwrap().as_ref().unwrap()).unwrap();
    let toml_text = sent["tomls"][0].as_str().expect("tomls[0] 必须是字符串");
    assert!(sent.get("toml").is_none());
    assert!(sent.get("run_realtime").is_none());
    assert!(
        !toml_text.contains("suffix"),
        "null 字段应被剥掉：{toml_text}"
    );
    let back: toml::Value = toml::from_str(toml_text).expect("发出去的必须是合法 TOML");
    let t = back.as_table().unwrap();
    for k in [
        "strategy",
        "problem",
        "runtime",
        "model_config",
        "post_process",
        "route",
        "factors",
    ] {
        assert!(t.contains_key(k), "转换后丢了必需字段 {k}");
    }
}

#[test]
fn strategy_register_passes_raw_toml_through() {
    let server = MockServer::start();
    let (body, cap) = capture_body();
    server.mock(|when, then| {
        when.method(POST)
            .path("/research/strategy-imports")
            .is_true(cap);
        then.status(200).body(r#"{"code":0,"msg":"ok","data":{"total":1,"inserted":1,"existing":0,"items":[{"strategy_code":"S1","inserted":true,"lifecycle":"暂停","toml_sha256":"abc"}]}}"#);
    });
    let raw = "strategy = \"S1\"\npost_process = \"WEIGHT\"\nroute = \"r1\"\nfactors = []\n\
               \n[problem]\nfreq = \"1D\"\nproblem_type = \"ts\"\n\
               \n[runtime]\nupdate_mode = \"auto\"\n\
               \n[model_config]\nmodel = \"TS003\"\n";
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(raw)
        .output()
        .unwrap();
    assert!(out.status.success());
    // 裸 TOML 必须原样上传，不做任何往返改写。
    let sent: serde_json::Value =
        serde_json::from_str(body.lock().unwrap().as_ref().unwrap()).unwrap();
    assert_eq!(sent["tomls"][0], raw);
}

#[test]
fn strategy_register_batches_files_in_one_request() {
    let server = MockServer::start();
    let (body, cap) = capture_body();
    let mock = server.mock(|when, then| {
        when.method(POST)
            .path("/research/strategy-imports")
            .is_true(cap);
        then.status(200).body(r#"{"code":0,"msg":"ok","data":{"total":2,"inserted":1,"existing":1,"items":[{"strategy_code":"STS_1D_NEW","inserted":false,"lifecycle":"实盘","toml_sha256":"aaa"},{"strategy_code":"STS_1D_SECOND","inserted":true,"lifecycle":"暂停","toml_sha256":"bbb"}]}}"#);
    });

    let tmp = tempfile::tempdir().unwrap();
    let first = tmp.path().join("first.json");
    let second = tmp.path().join("second.json");
    std::fs::write(&first, minimal_definition_json().to_string()).unwrap();
    let mut second_definition = minimal_definition_json();
    second_definition["strategy"] = serde_json::json!("STS_1D_SECOND");
    std::fs::write(&second, second_definition.to_string()).unwrap();

    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("strategy")
        .arg("register")
        .arg(&first)
        .arg(&second)
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    mock.assert();

    let sent: serde_json::Value =
        serde_json::from_str(body.lock().unwrap().as_ref().unwrap()).unwrap();
    assert_eq!(sent["tomls"].as_array().unwrap().len(), 2);
    let first_toml: toml::Value = toml::from_str(sent["tomls"][0].as_str().unwrap()).unwrap();
    let second_toml: toml::Value = toml::from_str(sent["tomls"][1].as_str().unwrap()).unwrap();
    assert_eq!(first_toml["strategy"].as_str(), Some("STS_1D_NEW"));
    assert_eq!(second_toml["strategy"].as_str(), Some("STS_1D_SECOND"));

    let v = json(&out.stdout);
    assert_eq!(v["total"], 2);
    assert_eq!(v["inserted"], 1);
    assert_eq!(v["existing"], 1);
    assert_eq!(v["items"][0]["lifecycle"], "实盘");
    assert_eq!(v["items"][1]["strategy_code"], "STS_1D_SECOND");
}

#[test]
fn strategy_register_rejects_more_than_100_files_before_reading() {
    let cfg = config_with_token("sk_test");
    let mut cmd = skz(&cfg);
    cmd.arg("strategy").arg("register");
    for index in 0..101 {
        cmd.arg(format!("missing-{index}.toml"));
    }
    let out = cmd.output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_params");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("最多读取 100")
    );
}

#[test]
fn strategy_register_rejects_removed_realtime_flag() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register", "--realtime"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_params");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--realtime")
    );
}

#[test]
fn strategy_register_rejects_missing_fields_before_network() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59935")
        .write_stdin(r#"{"strategy":"X","route":"r1"}"#)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let msg = json(&out.stderr)["error"]["message"].to_string();
    // 报「缺哪几个」，比后端笼统的 42201 可操作
    for k in [
        "problem",
        "runtime",
        "model_config",
        "post_process",
        "factors",
    ] {
        assert!(msg.contains(k), "报错该点名缺失的 {k}：{msg}");
    }
}

#[test]
fn strategy_register_rejects_unparseable_stdin() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59936")
        .write_stdin("这既不是 JSON 也不是 TOML: {{{")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_register_transport_error_is_check_existing() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "register"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59937")
        .write_stdin(minimal_definition_json().to_string())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "check_existing");
    assert_eq!(v["error"]["remediation"]["verifyWith"], "skz strategy list");
}

#[test]
fn strategy_memo_writes_from_stdin() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(PATCH)
            // memo 住在 research 面，不是 status 那个 /strategy/realtime/* 包装口
            // （那是另一个下游服务，打过去必然 404）。
            .path("/research/strategies/TS_1/memo")
            // 首尾空白由本地 trim 掉后再发，跟后端归一化同序。
            .json_body(serde_json::json!({"memo":"近 20 日回撤 -18%\n等下周复盘"}));
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":"TS_1","memo":"近 20 日回撤 -18%\n等下周复盘"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "memo", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin("  近 20 日回撤 -18%\n等下周复盘\n  ")
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["memo"], "近 20 日回撤 -18%\n等下周复盘");
}

#[test]
fn strategy_memo_clear_sends_empty_string() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(PATCH)
            .path("/research/strategies/TS_1/memo")
            .json_body(serde_json::json!({"memo":""}));
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":"TS_1","memo":""}}"#);
    });
    let cfg = config_with_token("sk_test");
    // --clear 时不读 stdin：这里故意喂一段正文，证明它被忽略而不是拼进请求。
    let out = skz(&cfg)
        .args(["strategy", "memo", "TS_1", "--clear"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin("这段不该被发出去")
        .output()
        .unwrap();
    assert!(out.status.success());
    m.assert();
    assert_eq!(json(&out.stdout)["memo"], "");
}

#[test]
fn strategy_memo_empty_stdin_is_not_a_clear() {
    // 关键防呆：空管道（上游命令没输出 / < /dev/null）绝不能被当成「清除」，
    // 那是不可恢复的覆盖写。必须 exit 2 并把人指向显式 --clear。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "memo", "TS_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59932")
        .write_stdin("   \n  ")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "fix_params");
    assert!(
        v["error"]["message"].as_str().unwrap().contains("--clear"),
        "空 stdin 的报错必须指向 --clear，否则用户不知道怎么清除：{v}"
    );
}

#[test]
fn strategy_memo_rejects_overlong_by_chars_not_bytes() {
    // 上限按 Unicode 字符计。10000 个中文 = 30000 字节，用 len() 判会误拦；
    // 这里正好 10000 个字符必须放行，10001 个才拦。
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(PATCH).path("/research/strategies/TS_1/memo");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"code":"TS_1","memo":"x"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let ok = skz(&cfg)
        .args(["strategy", "memo", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin("测".repeat(10_000))
        .output()
        .unwrap();
    assert!(ok.status.success(), "10000 个中文字符应放行");
    m.assert();

    // 超限走本地拦截，不发网络（指向没人监听的端口，有请求就会变成 exit 7）。
    let over = skz(&cfg)
        .args(["strategy", "memo", "TS_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59933")
        .write_stdin("测".repeat(10_001))
        .output()
        .unwrap();
    assert_eq!(over.status.code(), Some(2));
    assert_eq!(json(&over.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_memo_transport_error_is_check_existing() {
    // memo 是幂等覆盖写、重发无害，但仍归 check_existing 而不是 retry_later——
    // 「写一律不重试」是零例外规则，见 CLAUDE.md 不变量 1。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "memo", "TS_1"])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59934")
        .write_stdin("笔记")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    let v = json(&out.stderr);
    assert_eq!(v["error"]["action"], "check_existing");
    assert_eq!(v["error"]["retryable"], false);
    assert_eq!(
        v["error"]["remediation"]["verifyWith"],
        "skz strategy get <code>"
    );
}

#[test]
fn strategy_get_surfaces_memo() {
    // 回归：models 里漏掉 memo 字段时 serde 会静默丢弃（项目没有 deny_unknown_fields），
    // 命令照样 exit 0，只是笔记凭空消失——只有断言字段本身能抓到。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"code":"TS_1","base_freq":"日线","status":"暂停","description":"d","memo":"回撤超限，观察中","weight_type":"ts","outsample_sdt":"2025-01-01 00:00:00","update_time":"2026-07-31 12:00:00","tags":[],"recent_update":{"last_heartbeat":null,"latest_weight_date":null}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "get", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["memo"], "回撤超限，观察中");
}

#[test]
fn strategy_list_surfaces_memo() {
    // 列表侧的 memo 是后端后补的（先有详情、后进列表），同样会被漏掉的 model 静默丢弃。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"code":"TS_1","base_freq":"日线","status":"暂停","description":"d","memo":"观察中","factor_route":"ROUTE_A","weight_type":"ts","outsample_sdt":null,"last_heartbeat":null,"latest_weight_date":null,"tags":[]}],"page":1,"page_size":20,"total":1,"status_counts":{}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "list"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["items"][0]["memo"], "观察中");
    assert_eq!(json(&out.stdout)["items"][0]["factor_route"], "ROUTE_A");
}

#[test]
fn strategy_list_surfaces_create_time_in_cst_and_accepts_legacy_absence() {
    for (create_time, expected) in [
        (
            r#","create_time":"2026-08-13T08:10:00Z""#,
            Some("2026-08-13T16:10:00+08:00"),
        ),
        ("", None),
    ] {
        let server = MockServer::start();
        let body = format!(
            r#"{{"code":0,"msg":"ok","data":{{"items":[{{"code":"TS_1","base_freq":"日线","status":"暂停","description":"d"{create_time},"weight_type":"ts","outsample_sdt":null,"last_heartbeat":null,"latest_weight_date":null,"tags":[]}}],"page":1,"page_size":20,"total":1,"status_counts":{{}}}}}}"#
        );
        server.mock(|when, then| {
            when.method(GET).path("/research/strategies");
            then.status(200).body(body);
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["strategy", "list", "--sort", "create_time"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value = json(&out.stdout);
        match expected {
            Some(expected) => assert_eq!(value["items"][0]["create_time"], expected),
            None => assert!(value["items"][0]["create_time"].is_null()),
        }
    }
}

#[test]
fn strategy_latest_positions_selects_view_and_converts_update_time() {
    let server = MockServer::start();
    let ts = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/positions/latest")
            .query_param("weight_type", "ts");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"dt":"2026-08-10 00:00:00","symbol":"AAA","weight":0.0,"strategy":"TS_1","update_time":"2026-08-10 08:30:00"},{"dt":"2026-08-09 00:00:00","symbol":"BBB","weight":-0.25,"strategy":"TS_1","update_time":null}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "latest-positions", "--weight-type", "ts"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let body = json(&out.stdout);
    assert_eq!(body["items"][0]["dt"], "2026-08-10 00:00:00");
    assert_eq!(body["items"][0]["weight"], 0.0);
    assert_eq!(body["items"][0]["update_time"], "2026-08-10T16:30:00+08:00");
    assert!(body["items"][1]["update_time"].is_null());
    ts.assert_calls(1);

    let cs = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/positions/latest")
            .query_param("weight_type", "cs");
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"items":[]}}"#);
    });
    let out = skz(&cfg)
        .args(["strategy", "latest-positions", "--weight-type", "cs"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(json(&out.stdout)["items"].as_array().unwrap().is_empty());
    cs.assert_calls(1);
}

#[test]
fn strategy_latest_positions_rejects_unknown_weight_type_before_request() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "strategy",
            "latest-positions",
            "--weight-type",
            "long_short",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn strategy_cached_latest_positions_selects_cached_endpoint() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/positions/latest/cached")
            .query_param("weight_type", "cs");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"dt":"2026-08-10 00:00:00","symbol":"AAA","weight":0.5,"strategy":"CS_1","update_time":"2026-08-10 08:30:00"}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "cached-latest-positions", "--weight-type", "cs"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["items"][0]["strategy"], "CS_1");
    assert_eq!(
        json(&out.stdout)["items"][0]["update_time"],
        "2026-08-10T16:30:00+08:00"
    );
}

#[test]
fn research_write_40909_is_exit_5_without_retry() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(PATCH).path("/research/strategies/TS_1/memo");
        then.status(409)
            .body(r#"{"code":40909,"msg":"工作区正在初始化，请稍后重试","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "memo", "TS_1", "--clear"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
    m.assert_calls(1);
}

#[test]
fn strategy_get_tolerates_missing_memo() {
    // 老部署（未上 memo 的后端）不返回这个字段，不能因此解析失败 → exit 6。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"code":"TS_1","base_freq":"日线","status":"暂停","description":"d","weight_type":"ts","outsample_sdt":null,"update_time":null,"tags":[],"recent_update":{"last_heartbeat":null,"latest_weight_date":null}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "get", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["memo"], "");
}

#[cfg(unix)]
#[test]
fn strategy_memo_append_example_checks_server_memo_before_patch() {
    let text = include_str!("../plugin-src/books/skz-strategy/SKILL.md");
    let example = text
        .split("### 追加要先读回来（它是覆盖写）")
        .nth(1)
        .unwrap()
        .split("```bash\n")
        .nth(1)
        .unwrap()
        .split("```")
        .next()
        .unwrap();
    let entry = "2026-07-31 暂停：近 20 日回撤 -18%（阈值 -15%），等下周复盘";
    for (name, memo) in [
        ("missing", None),
        ("empty", Some(serde_json::json!(""))),
        (
            "existing",
            Some(serde_json::json!("旧记录\n含 %s、反斜杠\\\n\n")),
        ),
        ("null", Some(serde_json::Value::Null)),
        ("number", Some(serde_json::json!(42))),
        ("boolean", Some(serde_json::json!(false))),
        ("object", Some(serde_json::json!({}))),
        ("array", Some(serde_json::json!([]))),
    ] {
        let server = MockServer::start();
        let mut data = serde_json::json!({
            "code": "STS_1D_XXXX", "base_freq": "日线", "status": "暂停",
            "description": "d", "weight_type": "ts", "outsample_sdt": null,
            "update_time": null, "tags": [],
            "recent_update": {"last_heartbeat": null, "latest_weight_date": null}
        });
        let expected_memo = memo
            .as_ref()
            .and_then(serde_json::Value::as_str)
            .map(|old| format!("{old}\n{entry}").trim().to_owned());
        if let Some(memo) = memo {
            data["memo"] = memo;
        }
        let read = server.mock(|when, then| {
            when.method(GET)
                .path("/research/strategies/STS_1D_XXXX")
                .header("authorization", "Bearer sk_test");
            then.status(200)
                .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": data}));
        });
        let write = server.mock(|when, then| {
            let when = when
                .method(PATCH)
                .path("/research/strategies/STS_1D_XXXX/memo");
            if let Some(expected) = &expected_memo {
                when.json_body(serde_json::json!({"memo": expected}));
            }
            then.status(200).json_body(serde_json::json!({
                "code": 0, "msg": "ok",
                "data": {"code": "STS_1D_XXXX", "memo": expected_memo}
            }));
        });
        let cfg = config_with_token("sk_test");
        let out = std::process::Command::new("bash")
            .args([
                "-c",
                &format!("skz() {{ \"$SKZ_TEST_BIN\" \"$@\"; }}\n{example}"),
            ])
            .env("SKZ_TEST_BIN", env!("CARGO_BIN_EXE_skz"))
            .env("SKZ_BASE_URL", server.base_url())
            .env("HOME", cfg.path())
            .env("XDG_CONFIG_HOME", cfg.path())
            .env_remove("DSH_HOME")
            .output()
            .unwrap();
        read.assert_calls(1);
        if let Some(expected) = expected_memo {
            assert!(
                out.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            write.assert_calls(1);
            assert_eq!(json(&out.stdout)["memo"], expected);
        } else {
            write.assert_calls(0);
            assert_eq!(
                out.status.code(),
                Some(6),
                "{name}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(out.stdout.is_empty(), "{name}");
        }
    }
}

fn verify_write_script(server: &MockServer, cfg: &TempDir, args: &[&str]) -> std::process::Output {
    std::process::Command::new("python3")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/plugin-src/common/scripts/verify_write.py"
        ))
        .args(args)
        .env("SKZ_BIN", env!("CARGO_BIN_EXE_skz"))
        .env("SKZ_BASE_URL", server.base_url())
        .env("HOME", cfg.path())
        .env("XDG_CONFIG_HOME", cfg.path())
        .env_remove("DSH_HOME")
        .output()
        .unwrap()
}

#[test]
fn verify_write_problem_uses_cli_poll_evidence_not_run_summary() {
    let progress = serde_json::json!({
        "fcRunId": "run-1", "routeCode": "route-a", "problemCode": "problem-a",
        "status": "running", "done": false, "ok": false
    });
    for (field, replacement, confirmed) in [
        ("problemCode", Some(serde_json::json!("problem-a")), true),
        ("routeCode", None, true),
        (
            "problemCode",
            Some(serde_json::json!("other-problem")),
            false,
        ),
        ("fcRunId", Some(serde_json::json!("other-run")), false),
        ("routeCode", Some(serde_json::json!("other-route")), false),
        ("problemCode", None, false),
        ("status", Some(serde_json::json!("unknown")), false),
        ("ok", None, false),
    ] {
        let server = MockServer::start();
        let read = server.mock(|when, then| {
            when.method(GET)
                .path("/strategy/explore/runs")
                .query_param("page", "1")
                .query_param("size", "100");
            then.status(200).json_body(serde_json::json!({
                "page": 1, "size": 100, "total": 1, "items": [{
                    "fcRunId": "run-1", "routeCode": "route-a", "status": "running",
                    "statusText": "running", "done": false, "ok": false,
                    "errorCode": null, "errorMessage": null, "resultPath": null,
                    "createdAt": "2026-10-16T00:00:00Z", "finishedAt": null
                }]
            }));
        });
        let mut detail = progress.clone();
        if let Some(value) = replacement {
            detail[field] = value;
        } else {
            detail.as_object_mut().unwrap().remove(field);
        }
        let poll = server.mock(|when, then| {
            when.method(POST)
                .path("/strategy/explore/poll")
                .json_body(serde_json::json!({"runIds": ["run-1"]}));
            then.status(200).json_body(serde_json::json!([detail]));
        });
        let cfg = config_with_token("sk_test");
        let listed = skz(&cfg)
            .args(["explore", "runs", "--page", "1", "--size", "100"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert!(listed.status.success());
        assert!(
            json(&listed.stdout)["items"][0]
                .get("problemCode")
                .is_none()
        );
        let out = verify_write_script(
            &server,
            &cfg,
            &["explore.start", "--run-id", "run-1", "--code", "problem-a"],
        );
        assert_eq!(out.status.code(), Some(if confirmed { 0 } else { 2 }));
        let body = json(&out.stdout);
        assert_eq!(
            body["confirmed"],
            if confirmed {
                serde_json::json!(true)
            } else {
                serde_json::Value::Null
            },
            "{field}: {body}"
        );
        assert_eq!(body["safe_to_retry"], false);
        read.assert_calls(2);
        poll.assert_calls(1);
    }
}

#[test]
fn verify_write_tags_requires_explicit_cli_field_evidence() {
    for (tags, expected, confirmed) in [
        (None, serde_json::json!([]), None),
        (Some(serde_json::Value::Null), serde_json::json!([]), None),
        (
            Some(serde_json::json!([])),
            serde_json::json!([]),
            Some(true),
        ),
        (
            Some(serde_json::json!(["one"])),
            serde_json::json!([]),
            Some(false),
        ),
        (
            Some(serde_json::json!(["one"])),
            serde_json::json!(["one"]),
            Some(true),
        ),
        (
            Some(serde_json::json!([])),
            serde_json::json!(["one"]),
            Some(false),
        ),
        (Some(serde_json::json!({})), serde_json::json!([]), None),
        (Some(serde_json::json!([42])), serde_json::json!([]), None),
        (Some(serde_json::json!("one")), serde_json::json!([]), None),
    ] {
        for check_memo in [false, true] {
            let server = MockServer::start();
            let mut data = serde_json::json!({
                "code": "S1", "base_freq": "1d", "status": "live", "memo": "note",
                "description": "d", "weight_type": "ts", "outsample_sdt": null,
                "update_time": null,
                "recent_update": {"last_heartbeat": null, "latest_weight_date": null}
            });
            if let Some(tags) = &tags {
                data["tags"] = tags.clone();
            }
            let read = server.mock(|when, then| {
                when.method(GET).path("/research/strategies/S1");
                then.status(200)
                    .json_body(serde_json::json!({"code": 0, "msg": "ok", "data": data}));
            });
            let cfg = config_with_token("sk_test");
            if tags.is_none() {
                let legacy = skz(&cfg)
                    .args(["strategy", "get", "S1"])
                    .env("SKZ_BASE_URL", server.base_url())
                    .output()
                    .unwrap();
                assert!(legacy.status.success());
                assert_eq!(json(&legacy.stdout)["tags"], serde_json::json!([]));
            }
            let mut expected_fields = serde_json::json!({"tags": expected});
            if check_memo {
                expected_fields["memo"] = serde_json::json!("note");
            }
            let expected_json = expected_fields.to_string();
            let out = verify_write_script(
                &server,
                &cfg,
                &[
                    "strategy.write",
                    "--code",
                    "S1",
                    "--expected",
                    &expected_json,
                ],
            );
            assert_eq!(
                out.status.code(),
                Some(if confirmed.is_none() { 2 } else { 0 })
            );
            let body = json(&out.stdout);
            assert_eq!(body["confirmed"], serde_json::json!(confirmed), "{body}");
            assert_eq!(body["safe_to_retry"], false);
            read.assert_calls(if tags.is_none() { 2 } else { 1 });
        }
    }
}

#[test]
fn http_413_is_fix_params_not_internal() {
    // 请求体超上限是「改小输入就能过」。落到 _ => Internal(exit 6) 会让 agent
    // 当成内部故障放弃。本地预检通常先拦一道，这里是防御性兜底。
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1");
        then.status(413)
            .body(r#"{"code":41300,"msg":"payload too large","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "get", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
}

#[test]
fn problem_meta_unwraps() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/problems/meta");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"code_rule":"x","dataset_options":[{"label":"股票","value":"stock"}],"default_time_segments":[],"freq_options":[],"max_time_segment_date":"20250701","problem_types":[],"required_segments":[]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "meta"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["dataset_options"][0]["value"], "stock");
    assert_eq!(json(&out.stdout)["max_time_segment_date"], "20250701");
}

#[test]
fn problem_meta_accepts_legacy_response_without_max_date() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/problems/meta");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"dataset_options":[],"default_time_segments":[],"freq_options":[],"problem_types":[],"required_segments":[]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["problem", "meta"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(json(&out.stdout).get("max_time_segment_date").is_none());
}

// ── 只读模式（SKZ_READ_ONLY）────────────────────────────────────────
// 断言的重点是**请求没发出去**（`assert_calls(0)` / hits==0），不是退出码。
// 退出码只说明我们报了个错，唯有"零请求"能证明闸真的挡在了网络之前——
// 而"没花掉别人的钱"这件事，靠的正是后者。

/// 过得了 `strategy register` 本地必填字段校验的最小定义。
const MINIMAL_STRATEGY_TOML: &str = "\
[strategy]\n\
[problem]\n\
[runtime]\n\
[model_config]\n\
[post_process]\n\
[route]\n\
[factors]\n";

/// 过得了本地形态校验（32 位小写 hex）的赠予码。
const GIFT_CODE: &str = "0123456789abcdef0123456789abcdef";

/// 一个匹配任意路径的兜底 mock：只要 CLI 发出过任何请求，它的 hits 就非零。
fn catch_all<'a>(server: &'a MockServer) -> Mock<'a> {
    server.mock(|when, then| {
        when.any_request();
        then.status(200).body("{}");
    })
}

/// 全部写/触发命令。加新写命令时**同步加到这里**——这张表就是「新写命令有没有过闸」
/// 的唯一机械检查，漏登记等于漏掉一次可能花掉别人钱的调用。
fn write_commands() -> Vec<(&'static str, Vec<&'static str>, &'static str)> {
    vec![
        ("route create", vec!["route", "create"], r#"{"name":"x"}"#),
        (
            "problem create",
            vec!["problem", "create"],
            r#"{"name":"x"}"#,
        ),
        ("problem delete", vec!["problem", "delete", "PB_1"], ""),
        ("mine start", vec!["mine", "start", "--route", "RT_1"], ""),
        (
            "explore start",
            vec!["explore", "start", "--problem", "PB_1", "--route", "RT_1"],
            "",
        ),
        (
            "promote start",
            vec!["promote", "start", "EXP_1", "ST_1"],
            "",
        ),
        (
            "portfolio create",
            vec!["portfolio", "create"],
            r#"{"portfolio_code":"PF_1","candidate_strategies":["STS_1"],"rebalance_dates":["2025-01-01"],"base_market":"stock"}"#,
        ),
        (
            "portfolio build start",
            vec!["portfolio", "build", "start"],
            r#"{"market":"future","goal":"goal"}"#,
        ),
        (
            "portfolio build read",
            vec!["portfolio", "build", "read", "RUN1"],
            "",
        ),
        (
            "portfolio refresh",
            vec!["portfolio", "refresh", "PF_1"],
            "",
        ),
        ("factor delete", vec!["factor", "delete", "FT_1"], ""),
        (
            "factor delete-batch",
            vec!["factor", "delete-batch"],
            r#"{"factor_names":["FT_1"]}"#,
        ),
        (
            "experiment delete",
            vec!["experiment", "delete", "EXP_1", "ST_1"],
            "",
        ),
        (
            "experiment delete-run",
            vec!["experiment", "delete-run", "EXP_1"],
            "",
        ),
        // 不带 `--dry-run` 的形态才是写；`--dry-run` 是显式例外，
        // 由 `read_only_still_allows_factor_route_dry_run` 单独盯。
        (
            "factor-routes delete",
            vec!["factor-routes", "delete", "RT_1"],
            "",
        ),
        (
            "factor-routes create",
            vec!["factor-routes", "create"],
            r#"{"name":"x"}"#,
        ),
        (
            "gift create",
            vec![
                "gift",
                "create",
                "--asset-type",
                "strategy",
                "--asset",
                "STS_1",
                "--max-claims",
                "3",
            ],
            "",
        ),
        ("gift revoke", vec!["gift", "revoke", GIFT_CODE], ""),
        ("gift claim", vec!["gift", "claim", GIFT_CODE], ""),
        (
            "strategy status",
            vec!["strategy", "status", "ST_1", "--status", "实盘"],
            "",
        ),
        (
            "strategy research-status",
            vec!["strategy", "research-status", "ST_1", "--status", "暂停"],
            "",
        ),
        (
            "strategy refresh-one",
            vec!["strategy", "refresh-one", "ST_1"],
            "",
        ),
        (
            "strategy tag-add",
            vec!["strategy", "tag-add", "ST_1", "--tag", "t"],
            "",
        ),
        (
            "strategy tag-rm",
            vec!["strategy", "tag-rm", "ST_1", "t"],
            "",
        ),
        (
            "strategy memo",
            vec!["strategy", "memo", "ST_1"],
            "一行笔记",
        ),
        // register 的 stdin 要过本地必填字段校验才走到闸（见下面 `..._after_local_validation`）。
        (
            "strategy register",
            vec!["strategy", "register"],
            MINIMAL_STRATEGY_TOML,
        ),
        (
            "portfolio status",
            vec![
                "portfolio",
                "status",
                "PF_1",
                "--expected-status",
                "实盘",
                "--status",
                "暂停",
            ],
            "",
        ),
        ("portfolio delete", vec!["portfolio", "delete", "PF_1"], ""),
        (
            "llm-config create",
            vec!["llm-config", "create"],
            r#"{"name":"x"}"#,
        ),
        (
            "llm-config update",
            vec![
                "llm-config",
                "update",
                "00000000-0000-0000-0000-000000000001",
            ],
            r#"{"model":"x"}"#,
        ),
        (
            "llm-config probe",
            vec!["llm-config", "probe"],
            r#"{"configId":"00000000-0000-0000-0000-000000000001"}"#,
        ),
        (
            "llm-config delete",
            vec![
                "llm-config",
                "delete",
                "00000000-0000-0000-0000-000000000001",
            ],
            "",
        ),
        ("task create", vec!["task", "create"], r#"{"items":[]}"#),
        (
            "task retry-payment",
            vec!["task", "retry-payment", "T1"],
            "",
        ),
        ("task cancel", vec!["task", "cancel", "T1"], ""),
        (
            "stats delete-exploration-run",
            vec!["stats", "delete-exploration-run", "R1"],
            "",
        ),
        (
            "worker-task create",
            vec!["worker-task", "create"],
            r#"{"kind":"echo"}"#,
        ),
    ]
}

#[test]
fn read_only_refuses_every_write_without_sending_a_request() {
    for (label, args, stdin) in write_commands() {
        let server = MockServer::start();
        let any = catch_all(&server);
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(&args)
            .env("SKZ_BASE_URL", server.base_url())
            .env("SKZ_READ_ONLY", "1")
            .write_stdin(stdin)
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(8), "{label} 应当是 exit 8");
        let body = json(&out.stderr);
        assert_eq!(body["error"]["action"], "not_permitted", "{label}");
        assert_eq!(body["error"]["retryable"], false, "{label}");
        any.assert_calls(0);
    }
}

#[test]
fn read_only_still_allows_reads() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/market/markets");
        then.status(200)
            .body(r#"[{"market":"stock","count":5464}]"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .arg("markets")
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
}

/// 两个 `poll` 是 POST 但语义为读，只读模式必须照常放行——否则等于把"看看我之前
/// 那个付费任务跑完没有"也一起封了，而那恰恰是只读用户最需要的能力。
#[test]
fn read_only_still_allows_post_shaped_polls() {
    for (args, path) in [
        (["mine", "poll", "fc1"], "/strategy/miner/poll"),
        (["explore", "poll", "fc1"], "/strategy/explore/poll"),
    ] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path(path);
            then.status(200)
                .body(r#"[{"fcRunId":"fc1","status":"done","done":true,"ok":true}]"#);
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(args)
            .env("SKZ_BASE_URL", server.base_url())
            .env("SKZ_READ_ONLY", "1")
            .output()
            .unwrap();
        m.assert();
        assert!(out.status.success(), "{path} 在只读模式下应当放行");
    }
}

/// `factor-routes delete --dry-run` 是 DELETE 但后端零修改，只读模式必须放行——
/// 只读模式的动机就是"让人看清代价再决定"，把这份代价预告一并封掉恰好封掉了它自己想要的东西。
/// 同一条命令去掉 `--dry-run` 必须仍被拦（在 `write_commands()` 表里）。
#[test]
fn read_only_still_allows_factor_route_dry_run() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factor-routes/RT_1")
            .query_param("dry_run", "true");
        then.status(200).body(
            r#"{"code":0,"msg":"预演：未做任何修改","data":{"route_code":"RT_1","deleted":false,"dry_run":true,"mining_runs":3,"failed_mining_runs":[],"deleted_factors":12,"orphaned_factors":0}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor-routes", "delete", "RT_1", "--dry-run"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let body = json(&out.stdout);
    assert_eq!(body["deleted"], false);
    assert_eq!(body["mining_runs"], 3);
    assert_eq!(body["deleted_factors"], 12);
    assert_eq!(body["orphaned_factors"], 0);
}

/// 删除接口的两条软护栏（40906/40907）仍走 exit 7，但必须带 remediation 讲清"确认后带
/// --force 重发"——否则 `check_existing` 的字面意思（别重发）会把 agent 引向死角。
#[test]
fn soft_guardrail_conflict_carries_force_remediation() {
    for (code, args) in [
        (40907, vec!["factor-routes", "delete", "RT_1"]),
        (40906, vec!["experiment", "delete-run", "EXP_1"]),
    ] {
        let server = MockServer::start();
        let _m = server.mock(|when, then| {
            when.method(DELETE);
            then.status(409)
                .body(format!(r#"{{"code":{code},"msg":"护栏","data":null}}"#));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(&args)
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(7), "{code} 应当是 exit 7");
        let body = json(&out.stderr);
        assert_eq!(body["error"]["action"], "check_existing", "{code}");
        if code == 40907 {
            let why = body["error"]["remediation"]["why"].as_str().unwrap();
            for required in ["永久删除", "已软删", "deleted_factors", "人工确认"] {
                assert!(why.contains(required), "{why}");
            }
            assert!(!why.contains("孤儿"));
        }
        let howto = body["error"]["remediation"]["howTo"]
            .as_str()
            .unwrap_or_default();
        assert!(
            howto.contains("--force"),
            "{code} remediation 要点明 --force"
        );
    }
}

/// 普通 409（非软护栏码）不能被误挂上"带 --force 重发"的建议——40905「实盘更新任务正在跑」
/// 是硬拒绝，force 越不过去，给它这条建议等于教 agent 撞墙。
#[test]
fn hard_conflict_has_no_force_remediation() {
    let server = MockServer::start();
    let _m = server.mock(|when, then| {
        when.method(DELETE);
        then.status(409)
            .body(r#"{"code":40905,"msg":"该探索有实盘更新任务正在运行","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "delete-run", "EXP_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(7));
    let body = json(&out.stderr);
    assert_eq!(body["error"]["remediation"], serde_json::Value::Null);
}

/// 删路线部分失败：路线行已删、个别执行目录没清掉，后端仍回 200。退出码保持 0（用户意图达成、
/// 重发即续删），所以 `failed_mining_runs` 必须原样透出——它是 agent 唯一能看见这件事的地方。
#[test]
fn factor_route_delete_surfaces_partial_failure_at_exit_zero() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factor-routes/RT_1")
            .query_param("force", "true");
        then.status(200).body(
            r#"{"code":0,"msg":"路线已删除，部分挖掘执行未能清理，可重试","data":{"route_code":"RT_1","deleted":true,"dry_run":false,"mining_runs":2,"failed_mining_runs":["RT_1_20250101"],"deleted_factors":12,"orphaned_factors":0}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor-routes", "delete", "RT_1", "--force"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert_calls(1);
    assert_eq!(out.status.code(), Some(0));
    let body = json(&out.stdout);
    assert_eq!(body["deleted"], true);
    assert_eq!(body["deleted_factors"], 12);
    assert_eq!(body["failed_mining_runs"][0], "RT_1_20250101");
}

/// 不传 `--force` / `--dry-run` 时不发这两个 query 键（后端 `#[serde(default)]` 本就默认 false，
/// 显式发一个默认值只会让请求日志更难读）。
#[test]
fn delete_flags_absent_when_not_requested() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/experiments/EXP_1")
            .is_true(|req| req.query_params().is_empty());
        then.status(200)
            .body(r#"{"code":0,"msg":"ok","data":{"experiment_id":"EXP_1","deleted":true}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["experiment", "delete-run", "EXP_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
}

/// `SKZ_READ_ONLY=0` 报错而不是"关闭只读"。这条测的是防绕过：agent 撞到 exit 8 后
/// 最顺手的下一步就是 `SKZ_READ_ONLY=0 skz ...` 再试一次，这里必须拦住。
#[test]
fn read_only_falsey_values_are_errors_not_an_off_switch() {
    for value in ["0", "false", "off", "no", "ture"] {
        let server = MockServer::start();
        let any = catch_all(&server);
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["mine", "start", "--route", "RT_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .env("SKZ_READ_ONLY", value)
            .write_stdin("")
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(2),
            "SKZ_READ_ONLY={value:?} 应当报错"
        );
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
        any.assert_calls(0);
    }
}

#[test]
fn read_only_truthy_values_are_case_insensitive() {
    for value in ["1", "true", "TRUE", "On", " true "] {
        let server = MockServer::start();
        let any = catch_all(&server);
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["factor", "delete", "FT_1"])
            .env("SKZ_BASE_URL", server.base_url())
            .env("SKZ_READ_ONLY", value)
            .output()
            .unwrap();
        assert_eq!(
            out.status.code(),
            Some(8),
            "SKZ_READ_ONLY={value:?} 应当开启只读"
        );
        any.assert_calls(0);
    }
}

/// 变量不设 / 设成空 = 关闭。空串这条要单独钉：shell 里 `export SKZ_READ_ONLY=`
/// 是常见的"我不想要它"写法，不该变成报错。
#[test]
fn read_only_unset_or_empty_is_off() {
    for value in [None, Some("")] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(GET).path("/market/markets");
            then.status(200).body(r#"[{"market":"stock","count":1}]"#);
        });
        let cfg = config_with_token("sk_test");
        let mut cmd = skz(&cfg);
        cmd.arg("markets").env("SKZ_BASE_URL", server.base_url());
        if let Some(v) = value {
            cmd.env("SKZ_READ_ONLY", v);
        }
        let out = cmd.output().unwrap();
        m.assert();
        assert!(out.status.success(), "SKZ_READ_ONLY={value:?} 应当是关闭态");
    }
}

/// `auth status` 是只读闸唯一的验证手段（变量名打错会静默失效），必须如实反映。
#[test]
fn auth_status_reports_read_only_mode() {
    let cfg = config_with_token("sk_test");
    let on = skz(&cfg)
        .args(["auth", "status"])
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    assert!(on.status.success());
    assert_eq!(json(&on.stdout)["readOnly"], true);
    assert_eq!(json(&on.stdout)["present"], true);

    let off = skz(&cfg).args(["auth", "status"]).output().unwrap();
    assert_eq!(json(&off.stdout)["readOnly"], false);
}

/// remediation 是防绕过的一部分：agent 撞到工具报错的默认反应是换条路达成目标，
/// 而它手上有 shell、token 又在它读得到的文件里。少给一条线索就少一条路。
#[test]
fn read_only_remediation_leaks_no_endpoint_or_credential_hint() {
    let server = MockServer::start();
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["promote", "start", "EXP_1", "ST_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    let rendered = String::from_utf8(out.stderr).unwrap();
    for leak in [
        &server.base_url()[..],
        "credentials",
        "/research/",
        "/strategy/",
        "auth set",
        "SKZ_READ_ONLY",
    ] {
        assert!(
            !rendered.contains(leak),
            "只读 remediation 不该出现 {leak:?}：{rendered}"
        );
    }
}

/// 本地参数校验排在只读闸**前面**（闸在 client 传输层，stdin 解析/枚举校验在它上游）。
/// 所以只读机器上一条参数也错的写命令会先拿到 exit 2、改对了才拿到 exit 8。
/// 这是有意接受的：把闸提前到每条命令的入口就得维护一份命令清单，而那份清单一旦
/// 漏登记就是漏出一次真的写——比多一轮往返危险得多。钱始终没花出去，代价只是一次空转。
#[test]
fn local_validation_precedes_the_read_only_gate() {
    let server = MockServer::start();
    let any = catch_all(&server);
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "status", "ST_1", "--status", "不存在的状态"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    any.assert_calls(0); // 两道防线谁先响都行，唯一不能变的是请求没发出去
}

// ── 策略赠予（gift）────────────────────────────────────────────────

/// 发码：三个上限都是固定值域，本地枚举先拦一道，不为它发网络。
#[test]
fn gift_create_validates_fixed_bounds_locally() {
    // 「11 条策略」这组要每条值都不同——本地先去重再判上限，全传同一个值只会剩 1 条。
    let mut too_many: Vec<String> = vec![
        "gift".into(),
        "create".into(),
        "--asset-type".into(),
        "strategy".into(),
    ];
    for i in 0..11 {
        too_many.push("--asset".into());
        too_many.push(format!("STS_{i}"));
    }
    too_many.extend(["--max-claims".into(), "1".into()]);

    let cases: Vec<(&str, Vec<String>)> = vec![
        (
            "没给策略",
            [
                "gift",
                "create",
                "--asset-type",
                "strategy",
                "--max-claims",
                "1",
            ]
            .map(String::from)
            .to_vec(),
        ),
        ("超过 10 条", too_many),
        (
            "名额越界",
            [
                "gift",
                "create",
                "--asset-type",
                "strategy",
                "--asset",
                "STS_1",
                "--max-claims",
                "101",
            ]
            .map(String::from)
            .to_vec(),
        ),
        (
            "ttl 不在枚举里",
            [
                "gift",
                "create",
                "--asset-type",
                "strategy",
                "--asset",
                "STS_1",
                "--max-claims",
                "1",
                "--ttl-days",
                "2",
            ]
            .map(String::from)
            .to_vec(),
        ),
    ];

    for (label, args) in cases {
        let server = MockServer::start();
        let any = catch_all(&server);
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(&args)
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{label} 应当是 exit 2");
        any.assert_calls(0);
    }
}

/// 码形态本地校验：手滑贴少几位不该变成一次往返 + 一个含糊的「不存在或已过期」。
#[test]
fn gift_code_shape_is_validated_before_any_request() {
    for bad in ["abc", "0123456789ABCDEF0123456789ABCDEF"] {
        let server = MockServer::start();
        let any = catch_all(&server);
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["gift", "preview", bad])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad}");
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
        any.assert_calls(0);
    }
}

#[test]
fn gift_create_posts_deduped_codes_and_unwraps_envelope() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/gifts")
            .json_body(serde_json::json!({
                "asset_type": "factor_route",
                "asset_codes": ["STS_1", "STS_2"],
                "max_claims": 3,
                "ttl_days": 7
            }));
        then.status(200).body(
            r#"{"code":0,"msg":"赠予码已生成","data":{"gift_code":"0123456789abcdef0123456789abcdef","asset_type":"factor_route","asset_codes":["STS_1","STS_2"],"max_claims":3,"claimed":0,"ttl_days":7,"created_at":"2026-08-06T03:00:00Z","expires_at":"2026-08-13T03:00:00Z","status":"active","unavailable_asset_codes":[],"claim_records":[]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "gift",
            "create",
            "--asset-type",
            "factor-route",
            "--asset",
            "STS_1",
            "--asset",
            "STS_2",
            // 重复项本地去重后才发出去，否则后端会按 10 条上限把它算进去
            "--asset",
            "STS_1",
            "--max-claims",
            "3",
            "--ttl-days",
            "7",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let body = json(&out.stdout);
    assert_eq!(body["gift_code"], "0123456789abcdef0123456789abcdef");
    // 事件时刻换算成东八区（+8h）；`gift_code` 是 hex 串，不受影响。
    assert_eq!(body["created_at"], "2026-08-06T11:00:00+08:00");
    assert_eq!(body["expires_at"], "2026-08-13T11:00:00+08:00");
}

#[test]
fn gift_claim_surfaces_renamed_local_codes() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/gifts/claim")
            .json_body(serde_json::json!({"gift_code": GIFT_CODE}));
        then.status(200).body(
            r#"{"code":0,"msg":"赠予策略已入库","data":{"asset_type":"strategy","from_user_id":"u_a","items":[{"origin_code":"STS_1","target_code":"STS_1_G1","inserted":true,"renamed":true}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["gift", "claim", GIFT_CODE])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let body = json(&out.stdout);
    assert_eq!(body["items"][0]["target_code"], "STS_1_G1");
    assert_eq!(body["items"][0]["renamed"], true);
}

#[test]
fn gift_preview_posts_body_and_accepts_pending_resumable_without_expiry() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/gifts/preview")
            .json_body(serde_json::json!({"gift_code": GIFT_CODE}));
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"asset_type":"problem","from_user_id":"u_a","items":[{"origin_code":"PB_1","name":"p","description":"d","available":true,"reason":null}],"remaining_claims":1,"expires_at":null,"claimable":true,"already_claimed":false,"claim_status":"pending","resumable":true,"claim_reason":null}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["gift", "preview", GIFT_CODE])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    let body = json(&out.stdout);
    assert_eq!(body["claim_status"], "pending");
    assert_eq!(body["resumable"], true);
    assert!(body["expires_at"].is_null());
}

#[test]
fn gift_received_surfaces_claim_records() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/gifts/received");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"gift_code":"0123456789abcdef0123456789abcdef","recipient_user_id":"u_b","from_user_id":"u_a","asset_type":"factor_route","claimed_at":"2026-08-06T03:00:00Z","items":[{"origin_code":"RT_1","target_code":"RT_1_G1","inserted":true,"renamed":true}]}]}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["gift", "received"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(
        json(&out.stdout)["items"][0]["items"][0]["target_code"],
        "RT_1_G1"
    );
}

#[test]
fn gift_revoke_posts_body_and_fully_claimed_never_suggests_force() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(POST)
            .path("/research/gifts/revoke")
            .json_body(serde_json::json!({"gift_code": GIFT_CODE}));
        then.status(409)
            .body(r#"{"code":40911,"msg":"已全部领取","data":null}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["gift", "revoke", GIFT_CODE])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert_eq!(out.status.code(), Some(7));
    let rendered = json(&out.stderr)["error"]["remediation"].to_string();
    assert!(rendered.contains("不能再撤回"));
    assert!(!rendered.contains("--force"));
}

/// 领取的两个 409 与删除类命令的软护栏**数字撞车**（40907），语义却相反：
/// 那边可以 `--force` 越过，这边压根没有 force 一说。remediation 按端点挂，不按裸数字挂——
/// 挂错的代价是教 agent 去 force 一个 force 不了的东西。
#[test]
fn gift_claim_conflicts_never_suggest_force() {
    for (code, expect) in [(40907, "领完"), (40908, "退避")] {
        let server = MockServer::start();
        let _m = server.mock(|when, then| {
            when.method(POST);
            then.status(409)
                .body(format!(r#"{{"code":{code},"msg":"冲突","data":null}}"#));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["gift", "claim", GIFT_CODE])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();

        assert_eq!(out.status.code(), Some(7), "{code}");
        let body = json(&out.stderr);
        assert_eq!(body["error"]["action"], "check_existing", "{code}");
        let rendered = body["error"]["remediation"].to_string();
        assert!(rendered.contains(expect), "{code} remediation: {rendered}");
        assert!(
            !rendered.contains("--force"),
            "{code} 领取没有 force 一说，不该出现 --force：{rendered}"
        );
    }
}

/// 写超时 → exit 7 + `verifyWith`。领取的验证器是 `gift preview`（看 `already_claimed`），
/// 不是翻策略库——撞名时落地编号带 `_G{n}` 后缀，照原编号找会找不到。
#[test]
fn gift_claim_timeout_verifies_with_preview() {
    // 打一个没人监听的 loopback 端口 → 连接被拒，走 Error::Network 分支（同 route create 那条）。
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["gift", "claim", GIFT_CODE])
        .env("SKZ_BASE_URL", "http://127.0.0.1:59917")
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(7));
    let body = json(&out.stderr);
    assert_eq!(body["error"]["action"], "check_existing");
    assert_eq!(body["error"]["retryable"], false);
    assert_eq!(
        body["error"]["remediation"]["verifyWith"],
        "skz gift preview <gift_code>"
    );
}

/* ---------------- strategy live-analysis / experiment performance-report ---------------- */

#[test]
fn strategy_symbol_returns_forwards_filters_and_preserves_authoritative_fields() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/TS_1/symbol-daily-returns")
            .query_param("symbol", "SC999.INE")
            .query_param("start_date", "2026-09-01")
            .query_param("end_date", "2026-09-10")
            .query_param("page", "2")
            .query_param("page_size", "5000");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"strategy":"TS_1","weight_type":"ts","aggregation_method":"mean","items":[{"date":"2026-09-10","symbol":"SC999.INE","raw_return":0.03708698583951442,"contribution":0.012362328613171472}],"total":894,"page":2,"page_size":5000}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "strategy",
            "symbol-returns",
            "TS_1",
            "--symbol",
            "SC999.INE",
            "--from",
            "2026-09-01",
            "--to",
            "2026-09-10",
            "--page",
            "2",
            "--page-size",
            "5000",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert!(out.status.success());
    let value = json(&out.stdout);
    assert_eq!(value["weight_type"], "ts");
    assert_eq!(value["aggregation_method"], "mean");
    assert_eq!(value["items"][0]["raw_return"], 0.03708698583951442);
    assert_eq!(value["items"][0]["contribution"], 0.012362328613171472);
    m.assert_calls(1);
}

#[test]
fn strategy_symbol_returns_rejects_invalid_page_size_before_request() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/TS_1/symbol-daily-returns");
        then.status(200);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "symbol-returns", "TS_1", "--page-size", "5001"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();

    assert_eq!(out.status.code(), Some(2));
    assert_eq!(json(&out.stderr)["error"]["action"], "fix_params");
    m.assert_calls(0);
}

/// live/analysis 的 ready 响应：3 个交易日、四腿曲线 + 归一化三腿 + persisted 序列。
/// 数字刻意挑了手算友好的：cum 单利累加、rebase/超额/年化都能口算验证。
const LIVE_ANALYSIS_READY: &str = r#"{"code":0,"msg":"ok","data":{
  "source":"live","live_cutoff":"2023-01-01","as_of":"2026-08-28 00:00:00",
  "persisted":{
    "dates":["2026-08-26 00:00:00","2026-08-27 00:00:00"],
    "total_returns":[0.0,0.01],
    "nav":[1.0,1.01],
    "drawdowns":[{"回撤开始":"2025-08-12","回撤结束":"2025-10-09","净值回撤":-0.1}],
    "symbol_return_contributions":[{"symbol":"510300.SH","return":0.05}]},
  "rebuilt":{
    "status":"ready","error_code":null,
    "dates":["2024-01-01 00:00:00","2024-01-02 00:00:00","2024-01-03 00:00:00"],
    "curves":{
      "多空":{"cum":[0.10,0.20,0.40],"daily":[0.10,0.10,0.20],"drawdown":[0.0,0.0,0.0]},
      "多头":{"cum":[0.06,0.12,0.25],"daily":[0.06,0.06,0.13],"drawdown":[0.0,0.0,0.0]},
      "空头":{"cum":[0.04,0.08,0.15],"daily":[0.04,0.04,0.07],"drawdown":[0.0,0.0,0.0]},
      "基准":{"cum":[0.02,0.04,0.06],"daily":[0.02,0.02,0.02],"drawdown":[0.0,0.0,0.0]}},
    "normalized_20":{
      "多空":{"cum":[0.20,0.40,0.80],"daily":[0.20,0.20,0.40],"drawdown":[0.0,0.0,0.0]},
      "多头":{"cum":[0.12,0.24,0.50],"daily":[0.12,0.12,0.26],"drawdown":[0.0,0.0,0.0]},
      "空头":{"cum":[0.08,0.16,0.30],"daily":[0.08,0.08,0.14],"drawdown":[0.0,0.0,0.0]},
      "基准":{"cum":[0.04,0.08,0.12],"daily":[0.04,0.04,0.04],"drawdown":[0.0,0.0,0.0]}},
    "compare_metrics":{"多空":{"夏普比率":1.5}},
    "verdict":{"history":null,"recent":null},
    "trades":[]}}}"#;

#[test]
fn strategy_live_analysis_passthrough() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/TS_1/live/analysis");
        then.status(200).body(LIVE_ANALYSIS_READY);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "live-analysis", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["source"], "live");
    assert_eq!(v["rebuilt"]["status"], "ready");
    assert_eq!(v["rebuilt"]["curves"]["多空"]["cum"][2], 0.40);
    assert_eq!(v["persisted"]["nav"][1], 1.01);
    // 中文键回撤记录与 {symbol, return} 贡献行原样透传
    assert_eq!(v["persisted"]["drawdowns"][0]["回撤开始"], "2025-08-12");
    assert_eq!(
        v["persisted"]["symbol_return_contributions"][0]["return"],
        0.05
    );
    m.assert_calls(1);
}

#[test]
fn strategy_live_analysis_chart_rows_derive_and_rebase() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/TS_1/live/analysis");
        then.status(200).body(LIVE_ANALYSIS_READY);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "strategy",
            "live-analysis",
            "TS_1",
            "--chart-rows",
            "--from",
            "2024-01-02",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    // --from 命中第二行：日期轴截短，各腿 rebase 到区间起点。
    assert_eq!(
        v["dates"],
        serde_json::json!(["2024-01-02 00:00:00", "2024-01-03 00:00:00"])
    );
    assert_eq!(v["rows"][0]["多空"], 0.0);
    assert!((v["rows"][1]["多空"].as_f64().unwrap() - 0.2).abs() < 1e-12);
    // 归一化图派生腿：多头超额 = (0.50−0.24) − (0.12−0.08) = 0.22；空头超额 = (0.30−0.16) + (0.12−0.08) = 0.18。
    assert!((v["normalized_rows"][1]["多头超额"].as_f64().unwrap() - 0.22).abs() < 1e-12);
    assert!((v["normalized_rows"][1]["空头超额"].as_f64().unwrap() - 0.18).abs() < 1e-12);
    // 摘要：区间 1 天，归一化 cum 端点差 0.4 → 年化 100.8；缩放 = 归一化/原始 daily 标准差。
    let summary = &v["normalized_summary"];
    assert!((summary["annualized_return"].as_f64().unwrap() - 100.8).abs() < 1e-9);
    assert!(summary["scale"].as_f64().unwrap() > 1.0);
}

#[test]
fn strategy_live_analysis_chart_rows_falls_back_to_persisted_nav_when_not_ready() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/research/strategies/TS_1/live/analysis");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{
              "source":"live","live_cutoff":"2023-01-01","as_of":"2026-08-28",
              "persisted":{"dates":["2026-08-26 00:00:00","2026-08-27 00:00:00"],"nav":[1.0,1.02],"total_returns":[0.0,0.02],"drawdowns":[],"symbol_return_contributions":[]},
              "rebuilt":{"status":"unavailable","error_code":42201,"dates":[],"curves":{},"normalized_20":{},"compare_metrics":{},"trades":[]}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "live-analysis", "TS_1", "--chart-rows"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    // 前端 live-strategy-performance 降级口径：多空 = nav − 1，归一化图与摘要置空。
    assert_eq!(v["rows"][0]["多空"], 0.0);
    assert!((v["rows"][1]["多空"].as_f64().unwrap() - 0.02).abs() < 1e-12);
    assert_eq!(v["normalized_rows"].as_array().unwrap().len(), 0);
    assert!(v["normalized_summary"].is_null());
}

#[test]
fn strategy_live_analysis_notready_42201_retries_then_exit_5() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies/TS_1/live/analysis");
        then.status(422)
            .body(r#"{"code":42201,"msg":"data not ready"}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "live-analysis", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(5));
    assert_eq!(json(&out.stderr)["error"]["action"], "retry_later");
    m.assert_calls(3);
}

#[test]
fn experiment_performance_report_passthrough_and_chart_rows() {
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/research/experiments/EXP_1/strategies/TS_1/performance-report");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{
              "source":"backtest_snapshot","experiment_id":"EXP_1",
              "metrics":{"年化收益":0.12},"compare_metrics":{"多空":{"夏普比率":1.2}},
              "dates":["2017-01-04T00:00:00","2017-01-05T00:00:00"],
              "curves":{
                "多空":{"cum":[0.10,0.20],"daily":[0.10,0.10],"drawdown":[0.0,0.0]},
                "多头":{"cum":[0.06,0.12],"daily":[0.06,0.06],"drawdown":[0.0,0.0]},
                "空头":{"cum":[0.04,0.08],"daily":[0.04,0.04],"drawdown":[0.0,0.0]},
                "基准":{"cum":[0.02,0.04],"daily":[0.02,0.02],"drawdown":[0.0,0.0]}},
              "normalized_20":{
                "多空":{"cum":[0.20,0.40],"daily":[0.20,0.20],"drawdown":[0.0,0.0]},
                "多头":{"cum":[0.12,0.24],"daily":[0.12,0.12],"drawdown":[0.0,0.0]},
                "空头":{"cum":[0.08,0.16],"daily":[0.08,0.08],"drawdown":[0.0,0.0]},
                "基准":{"cum":[0.04,0.08],"daily":[0.04,0.04],"drawdown":[0.0,0.0]}},
              "drawdowns":[{"回撤开始":"2017-02-01","净值回撤":-0.05}],
              "symbol_returns":[{"symbol":"510300.SH","return":0.05}],
              "verdict":{"history":{"is_good":true}}}}"#,
        );
    });
    let cfg = config_with_token("sk_test");

    // 原样透传
    let out = skz(&cfg)
        .args(["experiment", "performance-report", "EXP_1", "TS_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["source"], "backtest_snapshot");
    assert_eq!(v["experiment_id"], "EXP_1");
    assert_eq!(v["symbol_returns"][0]["return"], 0.05);
    assert_eq!(v["dates"][0], "2017-01-04T00:00:00");

    // --chart-rows：全区间 rebase 到第一行（值不变），派生超额腿可用
    let out = skz(&cfg)
        .args([
            "experiment",
            "performance-report",
            "EXP_1",
            "TS_1",
            "--chart-rows",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    let v = json(&out.stdout);
    assert_eq!(v["rows"][1]["多空"], 0.10);
    assert!((v["normalized_rows"][1]["空头超额"].as_f64().unwrap() - 0.12).abs() < 1e-12);
    // 区间 1 天，归一化 cum 端点差 0.2 → 年化 0.2*252 = 50.4。
    assert!(
        (v["normalized_summary"]["annualized_return"]
            .as_f64()
            .unwrap()
            - 50.4)
            .abs()
            < 1e-9
    );
}

#[test]
fn newly_exposed_platform_routes_are_wired() {
    let raw_cases = [
        (GET, "/market/symbol-names", vec!["symbol-names"], ""),
        (GET, "/strategy/llm-configs", vec!["llm-config", "list"], ""),
        (
            POST,
            "/strategy/llm-configs",
            vec!["llm-config", "create"],
            r#"{"name":"n","apiKey":"12345","baseUrl":"https://x","model":"m"}"#,
        ),
        (
            PUT,
            "/strategy/llm-configs/1",
            vec!["llm-config", "update", "1"],
            r#"{"model":"m2"}"#,
        ),
        (
            POST,
            "/strategy/llm-configs/probe",
            vec!["llm-config", "probe"],
            r#"{"configId":"1"}"#,
        ),
        (
            POST,
            "/strategy/tasks/preview",
            vec!["task", "preview"],
            r#"{"items":[]}"#,
        ),
        (
            POST,
            "/strategy/tasks",
            vec!["task", "create"],
            r#"{"items":[]}"#,
        ),
        (GET, "/strategy/tasks", vec!["task", "list"], ""),
        (POST, "/strategy/tasks/poll", vec!["task", "poll", "T1"], ""),
        (
            GET,
            "/strategy/research-stats/factor-summary",
            vec!["stats", "factor-summary"],
            "",
        ),
        (
            GET,
            "/strategy/research-stats/factor-routes",
            vec!["stats", "factor-routes"],
            "",
        ),
        (
            GET,
            "/strategy/research-stats/mining-runs",
            vec!["stats", "mining-runs"],
            "",
        ),
        (
            GET,
            "/strategy/research-stats/mining-runs/R1/overview",
            vec!["stats", "mining-overview", "R1"],
            "",
        ),
        (
            GET,
            "/strategy/research-stats/route-stats",
            vec!["stats", "route-stats"],
            "",
        ),
        (
            GET,
            "/strategy/research-stats/exploration-runs",
            vec!["stats", "exploration-runs"],
            "",
        ),
    ];
    for (method, path, args, stdin) in raw_cases {
        assert_cli_route(method, path, &args, stdin, 200, "{}");
    }

    let void_cases = [
        (
            DELETE,
            "/strategy/llm-configs/1",
            vec!["llm-config", "delete", "1"],
        ),
        (DELETE, "/strategy/tasks/T1", vec!["task", "cancel", "T1"]),
        (
            POST,
            "/strategy/tasks/T1/retry-payment",
            vec!["task", "retry-payment", "T1"],
        ),
        (
            DELETE,
            "/strategy/research-stats/exploration-runs/R1",
            vec!["stats", "delete-exploration-run", "R1"],
        ),
    ];
    for (method, path, args) in void_cases {
        assert_cli_route(method, path, &args, "", 204, "");
    }
}

#[test]
fn newly_exposed_research_routes_are_wired() {
    let read_cases = [
        ("/research/workspace/status", vec!["workspace-status"]),
        ("/research/worker/tasks", vec!["worker-task", "list"]),
        (
            "/research/worker/tasks/T1",
            vec!["worker-task", "get", "T1"],
        ),
        (
            "/research/experiments/E1/strategies/S1",
            vec!["experiment", "strategy", "E1", "S1"],
        ),
        (
            "/research/experiments/E1/strategies/S1/trades",
            vec!["experiment", "trades", "E1", "S1"],
        ),
        (
            "/research/experiments/E1/strategies/S1/trades/K1/kline",
            vec!["experiment", "kline", "E1", "S1", "K1"],
        ),
    ];
    for (path, args) in read_cases {
        assert_cli_route(
            GET,
            path,
            &args,
            "",
            200,
            r#"{"code":0,"msg":"ok","data":{}}"#,
        );
    }

    assert_cli_route(
        POST,
        "/research/worker/tasks",
        &["worker-task", "create"],
        r#"{"kind":"echo"}"#,
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
    assert_cli_route(
        POST,
        "/research/factor-routes",
        &["factor-routes", "create"],
        r#"{"name":"route"}"#,
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
    assert_cli_route(
        PATCH,
        "/research/strategies/S1/status",
        &["strategy", "research-status", "S1", "--status", "暂停"],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{"code":"S1","status":"暂停"}}"#,
    );
    assert_cli_route(
        PATCH,
        "/research/portfolios/P1/status",
        &[
            "portfolio",
            "status",
            "P1",
            "--expected-status",
            "实盘",
            "--status",
            "暂停",
        ],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
    assert_cli_route(
        DELETE,
        "/research/portfolios/P1",
        &["portfolio", "delete", "P1"],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
}

#[test]
fn portfolio_report_and_single_refresh_are_wired() {
    let report = assert_cli_route(
        GET,
        "/research/portfolios/P1/report",
        &["portfolio", "report", "P1"],
        "",
        200,
        "<html>ok</html>",
    );
    assert_eq!(report["body"], "<html>ok</html>");

    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET)
            .path("/research/strategies")
            .query_param("page", "1")
            .query_param("page_size", "1000");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{"items":[{"base_freq":"1d","code":"S1","description":"d","last_heartbeat":null,"latest_weight_date":null,"outsample_sdt":null,"status":"实盘","tags":[],"weight_type":"ts"}],"page":1,"page_size":1000,"total":1,"status_counts":{}}}"#,
        );
    });
    let refresh = server.mock(|when, then| {
        when.method(POST)
            .path("/strategy/realtime/strategies/S1/refresh");
        then.status(202).body(
            r#"{"code":0,"msg":"ok","data":{"runId":"R1","status":"running","strategyCount":1,"startedAt":"2026-09-14T00:00:00Z","finishedAt":null,"message":"running"}}"#,
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["strategy", "refresh-one", "S1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    refresh.assert_calls(1);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn strategy_trade_commands_use_live_routes() {
    assert_cli_route(
        GET,
        "/research/strategies/S1/live/trades",
        &["strategy", "trades", "S1"],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{"items":[]}}"#,
    );
    assert_cli_route(
        GET,
        "/research/strategies/S1/live/trades/K1/kline",
        &["strategy", "kline", "S1", "K1"],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
}

#[test]
fn kline_commands_percent_encode_real_trade_keys() {
    let key = "601688.SH|2016-09-28T16:00:00|2016-11-11T16:00:00";
    assert_cli_route(
        GET,
        "/research/strategies/S1/live/trades/601688.SH|2016-09-28T16:00:00|2016-11-11T16:00:00/kline",
        &["strategy", "kline", "S1", key],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
    assert_cli_route(
        GET,
        "/research/experiments/E1/strategies/S1/trades/601688.SH|2016-09-28T16:00:00|2016-11-11T16:00:00/kline",
        &["experiment", "kline", "E1", "S1", key],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{}}"#,
    );
}

#[test]
fn portfolio_refresh_status_converts_event_times_and_preserves_null() {
    let data = assert_cli_route(
        GET,
        "/research/portfolios/P1/refresh-status",
        &["portfolio", "refresh-status", "P1"],
        "",
        200,
        r#"{"code":0,"msg":"ok","data":{"status":"running","submitted_at":"2026-09-13T20:00:00Z","updated_at":"2026-09-13T20:01:00Z","error":null,"details":{"date":"2026-09-13"}}}"#,
    );
    assert_eq!(data["submitted_at"], "2026-09-14T04:00:00+08:00");
    assert_eq!(data["updated_at"], "2026-09-14T04:01:00+08:00");
    assert_eq!(data["details"]["date"], "2026-09-13");
    assert!(data["error"].is_null());
    assert!(
        assert_cli_route(
            GET,
            "/research/portfolios/P1/refresh-status",
            &["portfolio", "refresh-status", "P1"],
            "",
            200,
            r#"{"code":0,"msg":"ok","data":null}"#,
        )
        .is_null()
    );
}

// OAuth 通过本机 mock 和手工回调测试，不打开浏览器或访问真实平台。
fn oauth_tokens(access: &str, refresh: &str) -> serde_json::Value {
    serde_json::json!({"access_token":access,"refresh_token":refresh,"token_type":"Bearer","expires_in":3600})
}

fn oauth_command(dir: &TempDir, server: &MockServer) -> std::process::Command {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_skz"));
    #[cfg(windows)]
    {
        assert!(
            cfg!(debug_assertions),
            "Windows 集成测试需要隔离配置的调试版 CLI"
        );
        cmd.env("SKZ_TEST_CONFIG_ROOT", dir.path());
    }
    cmd.env("XDG_CONFIG_HOME", dir.path())
        .env("HOME", dir.path())
        .env("SKZ_BASE_URL", format!("{}/open/v1", server.base_url()));
    cmd
}

fn oauth_login_process(dir: &TempDir, server: &MockServer) -> (std::process::Child, url::Url) {
    oauth_login_policy(dir, server, "--read-only")
}

fn oauth_login_policy(
    dir: &TempDir,
    server: &MockServer,
    policy: &str,
) -> (std::process::Child, url::Url) {
    use std::io::BufRead;
    server.mock(|when, then| {
        when.method(GET).path("/.well-known/openid-configuration");
        then.json_body(serde_json::json!({
            "authorization_endpoint":format!("{}/oauth/authorize", server.base_url()),
            // 模拟生产环境发现文档公布容器内网地址；CLI 应仍向配置的 API 发请求。
            "token_endpoint":"http://identity-api:5064/oauth/token",
        }));
    });
    let mut command = oauth_command(dir, server);
    command.args([
        "auth",
        "login",
        "browser",
        policy,
        "--no-browser",
        "--timeout",
        "10",
    ]);
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut reader = std::io::BufReader::new(child.stderr.take().unwrap());
    let mut prompt = String::new();
    reader.read_line(&mut prompt).unwrap();
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let url = url::Url::parse(line.trim()).unwrap();
    let params = url
        .query_pairs()
        .collect::<std::collections::HashMap<_, _>>();
    assert_eq!(params["client_id"], "skz-cli");
    assert!(prompt.contains(&params["state"][..6].to_ascii_uppercase()));
    let scopes: Vec<_> = params["scope"].split_whitespace().collect();
    assert!(scopes.contains(&"market:read") && scopes.contains(&"youpu:read"));
    assert_eq!(scopes.contains(&"youpu:write"), policy == "--allow-write");
    // 交回管道，失败测试仍能读取后续 JSON 错误。
    child.stderr = Some(reader.into_inner());
    (child, url)
}

fn oauth_callback(authorize: &url::Url, query: &str) -> String {
    use std::io::{Read, Write};
    let redirect = authorize
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .unwrap()
        .1
        .into_owned();
    let url = url::Url::parse(&redirect).unwrap();
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", url.port().unwrap())).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(15)))
        .unwrap();
    write!(
        stream,
        "GET /callback?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

#[path = "support/youpu.rs"]
mod youpu;

#[test]
fn oauth_login_uses_public_api_despite_internal_discovery_endpoint() {
    let dir = config_with_token("existing-key");
    let server = MockServer::start();
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/oauth/token")
            .header("content-type", "application/x-www-form-urlencoded")
            .body_includes("grant_type=authorization_code")
            .body_includes("client_id=skz-cli")
            .body_includes("code=private-code")
            .body_includes("code_verifier=");
        then.json_body(oauth_tokens("private-access", "private-refresh"));
    });
    let (child, authorize) = oauth_login_process(&dir, &server);
    let state = authorize
        .query_pairs()
        .find(|(k, _)| k == "state")
        .unwrap()
        .1
        .into_owned();
    let challenge = authorize
        .query_pairs()
        .find(|(k, _)| k == "code_challenge")
        .unwrap()
        .1
        .into_owned();
    assert_eq!(challenge.len(), 43);
    assert_eq!(
        authorize
            .query_pairs()
            .find(|(k, _)| k == "code_challenge_method")
            .unwrap()
            .1,
        "S256"
    );
    let response = oauth_callback(&authorize, &format!("code=private-code&state={state}"));
    assert!(response.starts_with("HTTP/1.1 303"));
    assert!(response.contains(&format!("Location: {}/oauth/success", server.base_url())));
    let stored = json(&std::fs::read(creds_file(dir.path())).unwrap());
    assert_eq!(stored["identities"]["browser"]["token"], "private-access");
    assert_eq!(
        stored["identities"]["browser"]["oauth"]["refresh_token"],
        "private-refresh"
    );
    assert_eq!(
        stored["identities"]["browser"]["oauth"]["token_endpoint"],
        format!("{}/oauth/token", server.base_url())
    );
    assert_eq!(stored["active"], "default");
    assert_eq!(stored["identities"]["default"]["token"], "existing-key");
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["authType"], "oauth");
    for secret in ["private-access", "private-refresh", "private-code"] {
        assert!(!String::from_utf8_lossy(&out.stdout).contains(secret));
        assert!(!String::from_utf8_lossy(&out.stderr).contains(secret));
        assert!(!response.contains(secret));
    }
    token.assert_calls(1);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(creds_file(dir.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }
}

#[test]
fn oauth_rejects_wrong_state_cancel_and_duplicate_code_without_token_exchange() {
    for query in [
        "code=secret&state=wrong",
        "error=access_denied&state=STATE",
        "code=a&code=b&state=STATE",
    ] {
        let dir = TempDir::new().unwrap();
        let server = MockServer::start();
        let token = server.mock(|when, then| {
            when.method(POST).path("/oauth/token");
            then.json_body(oauth_tokens("a", "b"));
        });
        let (child, authorize) = oauth_login_process(&dir, &server);
        let state = authorize
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let response = oauth_callback(&authorize, &query.replace("STATE", &state));
        assert!(response.starts_with("HTTP/1.1 400"));
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert!(!creds_file(dir.path()).exists());
        token.assert_calls(0);
    }
}

fn expired_oauth(dir: &TempDir, base: &str) {
    let path = creds_file(dir.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_vec(&serde_json::json!({
        "version":1,"active":"browser","identities":{"browser":{
            "account":"browser","token":"expired-access","writePolicy":"deny",
            "oauth":{"refresh_token":"old-refresh","expires_at":1,
                "token_endpoint":format!("{base}/oauth/token"),"base_url":format!("{base}/open/v1")}
        }}
    })).unwrap()).unwrap();
}

#[test]
fn id_oauth_refreshes_only_selected_identity_and_preserves_default() {
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    expired_oauth(&dir, &server.base_url());
    skz(&dir)
        .args(["auth", "add", "default", "--allow-write"])
        .write_stdin("sk_default")
        .assert()
        .success();
    skz(&dir)
        .args(["auth", "use", "default"])
        .assert()
        .success();
    let before_bytes = std::fs::read(creds_file(dir.path())).unwrap();
    let before = json(&before_bytes);
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/oauth/token")
            .body_includes("refresh_token=old-refresh");
        then.json_body(oauth_tokens("new-access", "new-refresh"));
    });
    let who = server.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/research/whoami")
            .header("authorization", "Bearer new-access");
        then.json_body(serde_json::json!({"code": 0, "msg": "ok", "data": {"user_id": "browser"}}));
    });
    let status = skz(&dir)
        .args(["--id", "browser", "auth", "status"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert_eq!(json(&status.stdout)["authType"], "oauth");
    assert_eq!(std::fs::read(creds_file(dir.path())).unwrap(), before_bytes);
    token.assert_calls(0);
    let out = oauth_command(&dir, &server)
        .args(["--id", "browser", "whoami"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    token.assert_calls(1);
    who.assert_calls(1);
    let after = json(&std::fs::read(creds_file(dir.path())).unwrap());
    assert_eq!(after["active"], "default");
    assert_eq!(
        after["identities"]["default"],
        before["identities"]["default"]
    );
    assert_eq!(after["identities"]["browser"]["token"], "new-access");
    assert_eq!(
        after["identities"]["browser"]["oauth"]["refresh_token"],
        "new-refresh"
    );
}

#[test]
fn oauth_parallel_commands_rotate_once_and_both_use_new_access_token() {
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    expired_oauth(&dir, &server.base_url());
    let token = server.mock(|when, then| {
        when.method(POST)
            .path("/oauth/token")
            .body_includes("grant_type=refresh_token")
            .body_includes("refresh_token=old-refresh");
        then.delay(std::time::Duration::from_millis(100))
            .json_body(oauth_tokens("new-access", "new-refresh"));
    });
    let who = server.mock(|when, then| {
        when.method(GET)
            .path("/open/v1/research/whoami")
            .header("authorization", "Bearer new-access");
        then.body(r#"{"code":0,"msg":"ok","data":{"user_id":"test-user"}}"#);
    });
    let mut children = Vec::new();
    for _ in 0..2 {
        let mut command = oauth_command(&dir, &server);
        command.arg("whoami");
        children.push(
            command
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::piped())
                .spawn()
                .unwrap(),
        );
    }
    for child in children {
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    token.assert_calls(1);
    who.assert_calls(2);
    let stored = json(&std::fs::read(creds_file(dir.path())).unwrap());
    assert_eq!(
        stored["identities"]["browser"]["oauth"]["refresh_token"],
        "new-refresh"
    );
}

#[test]
fn oauth_failed_rotation_is_not_replayed_and_never_sends_business_request() {
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    expired_oauth(&dir, &server.base_url());
    let token = server.mock(|when, then| {
        when.method(POST).path("/oauth/token");
        then.status(500)
            .body("old-refresh should never be reflected");
    });
    let business = server.mock(|when, then| {
        when.method(GET).path("/open/v1/research/whoami");
        then.status(200);
    });
    for _ in 0..2 {
        let out = skz(&dir)
            .env("SKZ_BASE_URL", format!("{}/open/v1", server.base_url()))
            .arg("whoami")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("old-refresh"));
        assert_eq!(json(&out.stderr)["error"]["action"], "fix_auth");
    }
    token.assert_calls(1);
    business.assert_calls(0);
    let out = skz(&dir).args(["auth", "status"]).output().unwrap();
    assert_eq!(json(&out.stdout)["loginRequired"], true);
}

#[test]
fn oauth_identity_cannot_be_used_with_other_api_server() {
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    expired_oauth(&dir, "https://api.example.com");
    let token = server.mock(|when, then| {
        when.method(POST);
        then.status(200);
    });
    let out = skz(&dir)
        .env("SKZ_BASE_URL", format!("{}/open/v1", server.base_url()))
        .arg("whoami")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    token.assert_calls(0);
}

#[test]
fn oauth_login_save_conflict_and_token_failure_never_show_success() {
    for conflict in [false, true] {
        let dir = TempDir::new().unwrap();
        let server = MockServer::start();
        let token = server.mock(|when, then| {
            when.method(POST).path("/oauth/token");
            if conflict {
                then.json_body(oauth_tokens("secret-access", "secret-refresh"));
            } else {
                then.status(400).body("secret-access secret-refresh");
            }
        });
        let (child, authorize) = oauth_login_process(&dir, &server);
        if conflict {
            skz(&dir)
                .args(["auth", "add", "browser", "--allow-write"])
                .write_stdin("concurrent-key")
                .assert()
                .success();
        }
        let state = authorize
            .query_pairs()
            .find(|(k, _)| k == "state")
            .unwrap()
            .1
            .into_owned();
        let response = oauth_callback(&authorize, &format!("code=private-code&state={state}"));
        assert!(response.starts_with("HTTP/1.1 400"));
        assert!(!response.contains("Location:"));
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(if conflict { 2 } else { 3 }));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("secret-"));
        if conflict {
            let stored = json(&std::fs::read(creds_file(dir.path())).unwrap());
            assert_eq!(stored["identities"]["browser"]["token"], "concurrent-key");
        } else {
            assert!(!creds_file(dir.path()).exists());
        }
        token.assert_calls(1);
    }
}

#[test]
fn oauth_login_timeout_and_invalid_options_do_not_save_credentials() {
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/.well-known/openid-configuration");
        then.json_body(serde_json::json!({
            "authorization_endpoint":format!("{}/oauth/authorize", server.base_url()),
            "token_endpoint":format!("{}/oauth/token", server.base_url()),
        }));
    });
    let out = oauth_command(&dir, &server)
        .args([
            "auth",
            "login",
            "browser",
            "--read-only",
            "--no-browser",
            "--timeout",
            "1",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    // 链接与进度写在 stderr，最终一行仍是结构化错误。
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        json(stderr.lines().last().unwrap().as_bytes())["error"]["action"],
        "fix_auth"
    );
    assert!(!creds_file(dir.path()).exists());
    for args in [
        vec!["auth", "login", "browser"],
        vec!["auth", "login", "browser", "--read-only", "--allow-write"],
        vec!["auth", "login", "browser", "--read-only", "--timeout", "0"],
        vec!["auth", "login", "INVALID", "--read-only"],
    ] {
        let out = oauth_command(&dir, &server).args(args).output().unwrap();
        assert_eq!(out.status.code(), Some(2));
    }
}

#[cfg(unix)]
#[test]
fn oauth_browser_launch_requires_explicit_flag() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    let server = MockServer::start();
    server.mock(|when, then| {
        when.method(GET).path("/.well-known/openid-configuration");
        then.json_body(serde_json::json!({
            "authorization_endpoint":format!("{}/oauth/authorize", server.base_url()),
            "token_endpoint":format!("{}/oauth/token", server.base_url()),
        }));
    });
    // 用本地桩检测启动行为，回归失败时也不会打开开发者的真实浏览器。
    let launcher = dir.path().join(if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    });
    std::fs::write(&launcher, "#!/bin/sh\n: > \"$0.opened\"\n").unwrap();
    std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o700)).unwrap();
    let marker = launcher.with_extension("opened");
    for browser in [false, true] {
        let mut command = oauth_command(&dir, &server);
        command.env("PATH", dir.path()).args([
            "auth",
            "login",
            "browser",
            "--read-only",
            "--timeout",
            "1",
        ]);
        if browser {
            command.arg("--browser");
        }
        let out = command.output().unwrap();
        assert_eq!(out.status.code(), Some(3));
        assert_eq!(marker.exists(), browser);
    }
    let out = oauth_command(&dir, &server)
        .args([
            "auth",
            "login",
            "browser",
            "--read-only",
            "--browser",
            "--no-browser",
        ])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn portfolio_create_accepts_full_toml_without_losing_advanced_parameters() {
    let server = MockServer::start();
    let portfolios = mock_portfolios(&server, &[]);
    let strategies = mock_live_strategies(&server, &["STS_1"]);
    let expected = serde_json::json!({
        "portfolio_code":"PF_1", "candidate_strategies":["STS_1"], "status":"暂停",
        "rebalance_dates":[], "rebalance_date_rules":["每月最后一天"],
        "lookback_days":120, "skip_existing":false, "strategy_selector":{},
        "symbol_selector":{"name":"allowed_symbols","symbols":["T999.CFX","TL999.CFX"]},
        "rebalance_method":"skfolio", "rebalance_params":{"lookback_days":252,
            "optimizer":"MeanRisk", "optimizer_params":{"max_weights":0.15,"risk_measure":"SEMI_VARIANCE"}}
    });
    let m = server.mock(|when, then| {
        when.method(POST).path("/research/portfolios").json_body(expected);
        then.status(202).body(r#"{"code":0,"msg":"ok","data":{"portfolio_code":"PF_1","status":"pending","run_id":"run1"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin(
            r#"
portfolio_code = "PF_1"
candidate_strategies = ["STS_1"]
status = "暂停"
rebalance_dates = []
rebalance_date_rules = ["每月最后一天"]
lookback_days = 120
skip_existing = false
rebalance_method = "skfolio"
[strategy_selector]
[symbol_selector]
name = "allowed_symbols"
symbols = ["T999.CFX", "TL999.CFX"]
[rebalance_params]
lookback_days = 252
optimizer = "MeanRisk"
[rebalance_params.optimizer_params]
max_weights = 0.15
risk_measure = "SEMI_VARIANCE"
"#,
        )
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    portfolios.assert();
    strategies.assert();
    m.assert();
    assert_eq!(json(&out.stdout)["run_id"], "run1");
}

#[test]
fn portfolio_create_imports_native_toml_dates_as_iso_strings() {
    let server = MockServer::start();
    let portfolios = mock_portfolios(&server, &[]);
    let strategies = mock_live_strategies(&server, &["STS_1"]);
    let m = server.mock(|when, then| {
        when.method(POST).path("/research/portfolios").json_body(serde_json::json!({
            "portfolio_code":"PF_DATE", "candidate_strategies":["STS_1"], "rebalance_dates":["2026-01-02"]
        }));
        then.status(202).body(r#"{"code":0,"data":{"portfolio_code":"PF_DATE","status":"pending"}}"#);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg).args(["portfolio", "create"])
        .env("SKZ_BASE_URL", server.base_url())
        .write_stdin("portfolio_code='PF_DATE'\ncandidate_strategies=['STS_1']\nrebalance_dates=[2026-01-02]\n")
        .output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    portfolios.assert();
    strategies.assert();
    m.assert();
}

#[test]
fn experiment_list_forwards_current_backend_paging_and_filters() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(GET)
            .path("/research/experiments")
            .query_param("page", "2")
            .query_param("page_size", "7")
            .query_param("q", "bonds")
            .query_param("freq", "1D")
            .query_param("pending_only", "true");
        then.json_body(
            serde_json::json!({"code":0,"data":{"items":[],"total":14,"page":2,"page_size":7}}),
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "experiment",
            "list",
            "--page",
            "2",
            "--page-size",
            "7",
            "--q",
            "bonds",
            "--freq",
            "1D",
            "--pending-only",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    mock.assert();
    let value = json(&out.stdout);
    assert_eq!(value["page"], 2);
    assert_eq!(value["page_size"], 7);
}

#[test]
fn experiment_candidates_support_optional_paging_without_changing_full_list_default() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(GET)
            .path("/research/experiments/E1/strategies")
            .query_param("page", "2")
            .query_param("page_size", "30");
        then.json_body(serde_json::json!({"code":0,"data":{"items":[],"total":35}}));
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "experiment",
            "strategies",
            "E1",
            "--page",
            "2",
            "--page-size",
            "30",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    mock.assert();
}

#[test]
fn portfolio_refresh_unknown_result_points_to_read_only_status() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "refresh", "PF1"])
        .env("SKZ_BASE_URL", format!("http://{address}"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(
        json(&out.stderr)["error"]["remediation"]["verifyWith"],
        "skz portfolio refresh-status <code>"
    );
}

#[test]
fn problem_list_summary_flag_and_strategy_count_match_backend() {
    let server = MockServer::start();
    let mock = server.mock(|when, then| {
        when.method(GET)
            .path("/research/problems")
            .query_param("with_summary", "true")
            .query_param("page", "2")
            .query_param("page_size", "10")
            .query_param("sort", "name")
            .query_param("order", "desc");
        then.json_body(serde_json::json!({"code":0,"data":{"items":[],"total":0}}));
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args([
            "problem",
            "list",
            "--with-summary",
            "--page",
            "2",
            "--page-size",
            "10",
            "--sort",
            "name",
            "--order",
            "desc",
        ])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    mock.assert();
}

#[test]
fn portfolio_get_accepts_response_over_10_mib() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(GET).path("/research/portfolios/PF_1");
        then.status(200).body(
            r#"{"code":0,"msg":"ok","data":{
                "meta":{"code":"PF_1","status":"实盘","base_market":"stock","base_freq":"1d",
                        "price_field":"close","rebalance_method":"equal_weight",
                        "lookback_days":60,"fee_bp":0.0,"digits":2,"symbol_count":3,
                        "sdt":"2024-01-01","edt":"2026-01-01"},
                "compare":{},"nav":{},"positions":{},"has_performance":false
            }}"#
            .replace(
                "\"msg\":\"ok\"",
                &format!("\"msg\":\"{}\"", "x".repeat(11 * 1024 * 1024)),
            ),
        );
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["portfolio", "get", "PF_1"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    m.assert();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["meta"]["code"], "PF_1");
    assert_eq!(json(&out.stdout)["has_performance"], false);
}

#[test]
fn factor_route_delete_help_explains_permanent_cascade_and_unknown_count() {
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor-routes", "delete", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let help = String::from_utf8(out.stdout).unwrap();
    for required in ["永久删除", "已软删", "人工确认", "deleted_factors", "未知"] {
        assert!(help.contains(required), "{required}: {help}");
    }
    assert!(!help.contains("孤儿"));
}

#[test]
fn factor_route_legacy_preview_keeps_count_unknown() {
    for orphaned in [0, 12] {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(DELETE)
                .path("/research/factor-routes/RT_1")
                .query_param("dry_run", "true");
            then.status(200).json_body(serde_json::json!({
                "code":0,"msg":"legacy","data":{
                    "route_code":"RT_1","deleted":false,"dry_run":true,
                    "mining_runs":3,"failed_mining_runs":[],"orphaned_factors":orphaned
                }
            }));
        });
        let cfg = config_with_token("sk_test");
        let out = skz(&cfg)
            .args(["factor-routes", "delete", "RT_1", "--dry-run"])
            .env("SKZ_BASE_URL", server.base_url())
            .output()
            .unwrap();
        m.assert_calls(1);
        assert!(out.status.success());
        let body = json(&out.stdout);
        assert!(body.as_object().unwrap().contains_key("deleted_factors"));
        assert!(body["deleted_factors"].is_null());
        assert_eq!(body["orphaned_factors"], orphaned);
    }
}

#[test]
fn factor_route_forced_preview_is_still_read_only_and_never_becomes_a_write() {
    let server = MockServer::start();
    let preview = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factor-routes/RT_1")
            .query_param("force", "true")
            .query_param("dry_run", "true");
        then.status(200).json_body(serde_json::json!({
            "code":0,"msg":"preview","data":{
                "route_code":"RT_1","deleted":false,"dry_run":true,
                "mining_runs":1,"failed_mining_runs":[],"deleted_factors":12,"orphaned_factors":0
            }
        }));
    });
    let actual = server.mock(|when, then| {
        when.method(DELETE)
            .path("/research/factor-routes/RT_1")
            .query_param_missing("dry_run");
        then.status(500);
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor-routes", "delete", "RT_1", "--force", "--dry-run"])
        .env("SKZ_BASE_URL", server.base_url())
        .env("SKZ_READ_ONLY", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["deleted_factors"], 12);
    preview.assert_calls(1);
    actual.assert_calls(0);
}

#[test]
fn factor_route_continuation_preserves_zero_for_this_call_only() {
    let server = MockServer::start();
    let m = server.mock(|when, then| {
        when.method(DELETE).path("/research/factor-routes/RT_1");
        then.status(200).json_body(serde_json::json!({
            "code":0,"msg":"ok","data":{
                "route_code":"RT_1","deleted":true,"dry_run":false,
                "mining_runs":1,"failed_mining_runs":[],"deleted_factors":0,"orphaned_factors":0
            }
        }));
    });
    let cfg = config_with_token("sk_test");
    let out = skz(&cfg)
        .args(["factor-routes", "delete", "RT_1", "--force"])
        .env("SKZ_BASE_URL", server.base_url())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(json(&out.stdout)["deleted_factors"], 0);
    m.assert_calls(1);
}
