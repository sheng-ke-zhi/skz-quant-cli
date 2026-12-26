//! skz CLI：解析扁平命令、映射退出码、原子 JSON 输出、接管 clap、panic hook。
//!
//! 成功 → stdout 一份紧凑 JSON + exit 0；失败 → stderr `{"error":{...}}` + 动作退出码。

use std::collections::{HashMap, HashSet};
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use skz::client::Client;
use skz::config::{self, Config};
use skz::credentials;
use skz::error::{Error, ErrorBody};
use skz::models::gift::GiftAssetType;
use skz::models::wallet::{PaidOperation, WalletCheck, WalletCosts};
use skz::plugin;
use skz::retry;
use skz::update;

mod youpu;

#[derive(Parser)]
#[command(
    name = "skz",
    about = "胜可知开放平台执行器（面向 AI agent）：市场数据只读查询 + 策略业务创建/触发",
    disable_version_flag = true,
    color = clap::ColorChoice::Never
)]
struct Cli {
    /// 人类排障用的美化输出（agent 勿用；不改变字段与结构）
    #[arg(long, global = true)]
    pretty: bool,

    /// 本次命令使用的身份名；省略时使用 auth use 设置的默认身份
    #[arg(long = "id", global = true, value_name = "IDENTITY")]
    selected_identity: Option<String>,

    /// 输出 CLI 与契约版本的 JSON
    #[arg(long = "version", short = 'V')]
    version: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    #[command(name = "__workbuddy-desktop", hide = true)]
    WorkbuddyDesktop {
        #[arg(long)]
        interactive: bool,
    },
    #[command(name = "__workbuddy-setup", hide = true)]
    WorkbuddySetup {
        #[arg(value_parser = ["check", "reset", "restore", "disable"])]
        action: String,
    },
    /// 有谱模型评测、训练期分析、历史报告与排行
    Youpu {
        #[command(subcommand)]
        action: youpu::YoupuCmd,
    },
    /// 数据集及标的数量（先用它选 market）
    Markets,
    /// 标的分页查询；带 --keyword 即为搜索
    Symbols {
        #[arg(long)]
        market: Option<String>,
        #[arg(long)]
        keyword: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 5)]
        size: u32,
    },
    /// 批量标的名称映射
    #[command(name = "symbol-names")]
    SymbolNames,
    /// 共享行情数据（研究面读）
    #[command(name = "market-data")]
    MarketData {
        #[command(subcommand)]
        action: MarketDataCmd,
    },
    /// 交易日历
    Calendar {
        exchange: String,
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        end: Option<String>,
        #[arg(long = "only-open")]
        only_open: bool,
    },
    /// 研究方向：创建（写）/ 查已采用路线（读）
    Route {
        #[command(subcommand)]
        action: RouteCmd,
    },
    /// 研究问题：创建·删除（写）/ 元数据·列表·详情（研究面读）
    Problem {
        #[command(subcommand)]
        action: ProblemCmd,
    },
    /// 因子挖掘（策略业务）：触发（写）/ 列表 / 批量轮询
    Mine {
        #[command(subcommand)]
        action: MineCmd,
    },
    /// 策略探索：触发（写）/ 单查 / 列表 / 批量轮询
    Explore {
        #[command(subcommand)]
        action: ExploreCmd,
    },
    /// 因子库（研究面读）：概览 / 列表 / 详情 / 软删
    Factor {
        #[command(subcommand)]
        action: FactorCmd,
    },
    /// 研究方向全集（研究面读）：GET /research/factor-routes
    #[command(name = "factor-routes")]
    FactorRoutes {
        #[command(subcommand)]
        action: FactorRoutesCmd,
    },
    /// 因子挖掘成果（研究面读）：run 列表 / overview / 挖出的因子清单
    Mining {
        #[command(subcommand)]
        action: MiningCmd,
    },
    /// 实盘策略（研究面读 + 实盘写）：库/详情/富读 + 状态/标签
    Strategy {
        #[command(subcommand)]
        action: StrategyCmd,
    },
    /// 探索实验（研究面）：列表 / 概览 / 候选 / 评审矩阵 / 删除候选
    Experiment {
        #[command(subcommand)]
        action: ExperimentCmd,
    },
    /// 保存入库（写）+ 轮询：候选策略 → 暂停态策略资产
    Promote {
        #[command(subcommand)]
        action: PromoteCmd,
    },
    /// 投研资产赠予（研究面）：发码 / 发出与领取历史 / 撤回 / 预览 / 领取
    Gift {
        #[command(subcommand)]
        action: GiftCmd,
    },
    /// 组合资产（研究面读 + 花钱写）：库列表/详情 + 建组合（触发 FC 组合优化）
    Portfolio {
        #[command(subcommand)]
        action: PortfolioCmd,
    },
    /// 账户钱包：余额、CLI 固定价目与可负担性检查
    Wallet {
        #[command(subcommand)]
        action: WalletCmd,
    },
    /// 自定义大模型配置
    #[command(name = "llm-config")]
    LlmConfig {
        #[command(subcommand)]
        action: LlmConfigCmd,
    },
    /// 统一研究任务
    Task {
        #[command(subcommand)]
        action: TaskCmd,
    },
    /// 工作台研究统计
    Stats {
        #[command(subcommand)]
        action: StatsCmd,
    },
    /// Research Worker 短任务
    #[command(name = "worker-task")]
    WorkerTask {
        #[command(subcommand)]
        action: WorkerTaskCmd,
    },
    /// 当前 Research workspace 状态
    WorkspaceStatus,
    /// 开放平台身份自检（研究面读）：GET /research/whoami
    Whoami,
    /// 自更新；独立 Windows 安装包默认只打开升级窗口，点击“开始升级”才安装
    ///
    /// 独立 Windows 安装渠道可直接运行 skz update 打开窗口，不会立即安装或重启。
    /// 其他渠道按安装渠道升级，随后核对本机 plugin。
    Update {
        /// 仅检查独立 Windows 安装渠道的新版本
        #[arg(long, conflicts_with = "download")]
        check: bool,
        /// 下载并校验 Windows 安装包，不启动安装
        #[arg(long)]
        download: bool,
    },
    /// 凭据管理
    Auth {
        #[command(subcommand)]
        action: AuthCmd,
    },
    /// SKZ plugin：安装 / 查状态 / 升级 / 卸载
    Plugin {
        #[command(subcommand)]
        action: PluginCmd,
    },
}

#[derive(Subcommand)]
enum PluginCmd {
    /// 安装当前 CLI 随附的 SKZ plugin
    Install {
        /// claude | codex | openclaw | hermes | dsh | workbuddy (Windows) | all
        #[arg(value_name = "TARGET")]
        target: String,
    },
    /// 检查原生 plugin、随包版本和内容完整性
    Status {
        #[arg(value_name = "TARGET")]
        target: String,
    },
    /// 重装当前 CLI 随附的 SKZ plugin
    Upgrade {
        #[arg(value_name = "TARGET")]
        target: String,
    },
    /// 卸载由 SKZ 管理的 plugin
    Uninstall {
        #[arg(value_name = "TARGET")]
        target: String,
    },
}

#[derive(Subcommand)]
enum WalletCmd {
    /// 查询现金、额度钱包与合计可用余额
    Balance,
    /// 查看当前 CLI 版本内置的付费操作价目
    Costs,
    /// 按当前余额检查指定数量的操作是否负担得起
    Check {
        #[arg(value_enum)]
        operation: PaidOperation,
        #[arg(long, default_value_t = 1)]
        qty: u32,
    },
}

#[derive(Subcommand)]
enum LlmConfigCmd {
    List,
    /// 从 stdin 读取 JSON 配置
    Create,
    /// 从 stdin 读取至少一个待更新字段
    Update {
        id: String,
    },
    /// 从 stdin 读取 configId 或临时连接参数
    Probe,
    Delete {
        id: String,
    },
}

#[derive(Subcommand)]
enum TaskCmd {
    /// 从 stdin 读取 items，只预估费用与重复风险
    Preview,
    /// 从 stdin 读取 items，批量入队
    Create,
    List {
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 20)]
        size: u32,
    },
    Poll {
        ids: Vec<String>,
    },
    #[command(name = "retry-payment")]
    RetryPayment {
        id: String,
    },
    Cancel {
        id: String,
    },
}

#[derive(Subcommand)]
enum StatsCmd {
    #[command(name = "factor-summary")]
    FactorSummary,
    #[command(name = "factor-routes")]
    FactorRoutes,
    #[command(name = "mining-runs")]
    MiningRuns {
        #[arg(long = "route-code")]
        route_code: Option<String>,
    },
    #[command(name = "mining-overview")]
    MiningOverview { run_id: String },
    #[command(name = "route-stats")]
    RouteStats,
    #[command(name = "exploration-runs")]
    ExplorationRuns,
    #[command(name = "delete-exploration-run")]
    DeleteExplorationRun { run_id: String },
}

#[derive(Subcommand)]
enum WorkerTaskCmd {
    List,
    Get {
        id: String,
    },
    /// 从 stdin 读取 JSON body
    Create,
}

#[derive(Subcommand)]
enum RouteCmd {
    /// 创建研究方向（写）：从 stdin 读一份 JSON body，POST /strategy/routes，返回 {routeCode}
    Create,
    /// 已采用路线列表（读）：GET /strategy/routes/adopted，供 explore 挑 routeCode
    Adopted,
}

#[derive(Subcommand)]
enum ProblemCmd {
    /// 创建研究问题（写）：从 stdin 读一份 JSON body，POST /strategy/problems，返回 {problemCode}
    Create,
    /// 元数据（读）：GET /research/problems/meta —— 建 problem 前发现合法 type/dataset/freq
    Meta,
    /// 研究问题列表（读）：GET /research/problems
    List {
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        dataset: Option<String>,
        #[arg(long)]
        freq: Option<String>,
        #[arg(long)]
        source: Option<String>,
        #[arg(long = "type")]
        problem_type: Option<String>,
        /// 同时读取关联策略数量
        #[arg(long)]
        with_summary: bool,
        #[arg(long)]
        page: Option<u32>,
        #[arg(long = "page-size")]
        page_size: Option<u32>,
        #[arg(long)]
        sort: Option<String>,
        #[arg(long)]
        order: Option<String>,
    },
    /// 研究问题详情（读）：GET /research/problems/{code}
    Get { code: String },
    /// 删除用户研究问题（写，物理删，不重试）：DELETE /research/problems/{code}
    Delete { code: String },
}

#[derive(Subcommand)]
enum MineCmd {
    /// 触发因子挖掘（写，扣费）：POST /strategy/miner/runs，返回 {fcRunId,status,routeCode}
    Start {
        #[arg(long)]
        route: String,
        /// 当前账号已保存的模型配置 ID；省略使用平台模型，自定义模型仍收取平台挖掘费。
        /// 指定后启动前自动对该配置做一次可用性探测，探测消耗自有模型额度，
        /// 需 --allow-llm-probe 或交互确认
        #[arg(long)]
        llm_config: Option<String>,
        /// 授权启动前的模型可用性探测（消耗自有模型额度）；非交互未带时拒绝启动
        #[arg(long)]
        allow_llm_probe: bool,
    },
    /// 策略挖掘运行列表（读，分页）：GET /strategy/miner/runs
    Runs {
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 5)]
        size: u32,
    },
    /// 批量轮询进度（读）：POST /strategy/miner/poll，最多 100 个 fcRunId
    Poll {
        /// 一个或多个 fcRunId（空格分隔）
        ids: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ExploreCmd {
    /// 触发策略探索（写，扣费）：POST /strategy/explore，返回 {fcRunId,status}
    Start {
        #[arg(long)]
        problem: String,
        #[arg(long)]
        route: String,
        #[arg(long = "conversation-id")]
        conversation_id: Option<String>,
        #[arg(long = "tool-call-id")]
        tool_call_id: Option<String>,
    },
    /// 单个探索任务实时进度（读）：GET /strategy/explore/{fcRunId}
    Get { fc_run_id: String },
    /// 探索运行列表（读，分页）：GET /strategy/explore/runs
    Runs {
        #[arg(long)]
        status: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long, default_value_t = 5)]
        size: u32,
    },
    /// 批量轮询进度（读）：POST /strategy/explore/poll，最多 100 个 fcRunId
    Poll {
        /// 一个或多个 fcRunId（空格分隔）
        ids: Vec<String>,
    },
}

#[derive(Subcommand)]
enum FactorCmd {
    /// 批量软删（写，不重试）：stdin JSON 含 factor_names（1–1000 项）及可选 reason；须检查 failed_count
    DeleteBatch,
    /// 概览统计（读）：GET /research/factors/summary
    Summary,
    /// 因子列表（读，分页/筛选/排序）：GET /research/factors
    List {
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        route: Option<String>,
        #[arg(long)]
        engine: Option<String>,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long)]
        sort: Option<String>,
        #[arg(long)]
        order: Option<String>,
        #[arg(long = "include-deleted")]
        include_deleted: bool,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long = "page-size", default_value_t = 5)]
        page_size: u32,
    },
    /// 单因子详情（读）：GET /research/factors/{factor_name}
    Get { factor_name: String },
    /// 逻辑审核·软删（写，不重试）：DELETE /research/factors/{factor_name}
    Delete {
        factor_name: String,
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Subcommand)]
enum FactorRoutesCmd {
    /// 路线全集（读）：GET /research/factor-routes
    List,
    /// 从 stdin 读取 JSON，创建 Research 侧因子路线
    Create,
    /// 永久删除路线、全部关联因子（含已软删）、标签、评估、汇总及挖掘执行（写，须人工确认，不重试）：DELETE /research/factor-routes/{code}
    Delete {
        code: String,
        /// 越过两条软护栏（名下仍有因子 / 执行目录最近有写入）
        #[arg(long)]
        force: bool,
        /// 零修改预演：deleted_factors 为将永久删除的因子数（含已软删），同时返回挖掘执行数；缺失/null 表示未知，须停止实删
        #[arg(long = "dry-run")]
        dry_run: bool,
    },
}

#[derive(Subcommand)]
enum MiningCmd {
    /// 挖掘 run 列表（读）：GET /research/mining/runs
    Runs {
        #[arg(long)]
        route: Option<String>,
    },
    /// 物理删除单次已落盘挖掘结果（写，不重试）：DELETE /research/mining/runs/{run_id}
    #[command(name = "delete-run")]
    DeleteRun {
        run_id: String,
        /// 越过“目录最近仍有写入”的软护栏
        #[arg(long)]
        force: bool,
    },
    /// 单次 run 概览（读）：GET /research/mining/{run_id}/overview
    Overview { run_id: String },
    /// 单次 run 挖出的因子（读，分页/筛选/排序）：GET /research/mining/{run_id}/factors
    Factors {
        run_id: String,
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        group: Option<String>,
        #[arg(long = "pos-min")]
        pos_min: Option<f64>,
        #[arg(long)]
        sort: Option<String>,
        #[arg(long)]
        order: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long = "page-size", default_value_t = 5)]
        page_size: u32,
    },
}

#[derive(Subcommand)]
enum StrategyCmd {
    /// 实盘库列表（读）：GET /research/strategies
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        route: Option<String>,
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        sort: Option<String>,
        #[arg(long)]
        order: Option<String>,
        #[arg(long = "with-metrics")]
        with_metrics: bool,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long = "page-size", default_value_t = 5)]
        page_size: u32,
    },
    /// 详情（读）：GET /research/strategies/{code}
    Get {
        code: String,
        #[arg(
            long,
            help = "要求服务端明确返回字符串 memo；追加笔记前使用，缺失时停止"
        )]
        require_memo: bool,
        #[arg(long, help = "要求服务端明确返回字符串数组 tags；标签写后核验时使用")]
        require_tags: bool,
    },
    /// 指标（读）：GET /research/strategies/{code}/metrics
    Metrics { code: String },
    /// 净值（读）：GET /research/strategies/{code}/nav
    Nav { code: String },
    /// 分时段（读）：GET /research/strategies/{code}/segments
    Segments { code: String },
    /// 月度/年度（读）：GET /research/strategies/{code}/periodic
    Periodic { code: String },
    /// 持仓（读）：GET /research/strategies/{code}/positions
    Positions { code: String },
    /// 分品种日收益（读）：后端同时返回原始收益与按策略口径计算的贡献
    #[command(name = "symbol-returns")]
    SymbolReturns {
        code: String,
        /// 精确筛选品种代码
        #[arg(long)]
        symbol: Option<String>,
        /// 起始交易日 YYYY-MM-DD（含）
        #[arg(long)]
        from: Option<String>,
        /// 结束交易日 YYYY-MM-DD（含）
        #[arg(long)]
        to: Option<String>,
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long = "page-size", default_value_t = 1000)]
        page_size: u32,
    },
    /// 批量最新仓位（读）：GET /research/strategies/positions/latest?weight_type=ts|cs
    #[command(name = "latest-positions")]
    LatestPositions {
        /// ts = 时序策略逐标的最新权重；cs = 截面策略最新完整截面
        #[arg(long = "weight-type", value_parser = ["ts", "cs"])]
        weight_type: String,
    },
    /// 批量最新仓位缓存（读，最多可陈旧 900 秒）
    #[command(name = "cached-latest-positions")]
    CachedLatestPositions {
        #[arg(long = "weight-type", value_parser = ["ts", "cs"])]
        weight_type: String,
    },
    /// 近期评估（读）：GET /research/strategies/{code}/recent-eval
    #[command(name = "recent-eval")]
    RecentEval { code: String },
    /// 定义（读）：GET /research/strategies/{code}/definition
    Definition { code: String },
    /// 关键交易复盘（读）：GET /research/strategies/{code}/live/trades
    Trades {
        code: String,
        #[arg(long)]
        year: Option<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    /// 出入场 K 线（读）：GET /research/strategies/{code}/live/trades/{kline_key}/kline
    Kline { code: String, kline_key: String },
    /// 实盘分析（读）：GET /research/strategies/{code}/live/analysis
    /// 持久化序列 + 按权重重建的分腿曲线（多空/多头/空头/基准/超额 × cum/daily/drawdown）。
    /// ⚠️ 全量响应数百 KB 起，agent 省上下文优先 --chart-rows。
    #[command(name = "live-analysis")]
    LiveAnalysis {
        code: String,
        /// 输出前端同款图表行（区间 rebase + 超额腿派生 + 缩放/年化摘要）而非原样 JSON；
        /// rebuilt 非 ready 时按前端口径降级为 persisted.nav（多空 = nav−1）
        #[arg(long = "chart-rows")]
        chart_rows: bool,
        /// 可见区间起点 YYYY-MM-DD（含端点；各腿 rebase 到该日）
        #[arg(long)]
        from: Option<String>,
        /// 可见区间终点 YYYY-MM-DD（含端点）
        #[arg(long)]
        to: Option<String>,
    },
    /// 切换实盘状态（写，不重试）：PATCH /strategy/realtime/strategies/{code}/status
    Status {
        code: String,
        #[arg(long)]
        status: String,
    },
    /// 直接写 Research 资产状态
    #[command(name = "research-status")]
    ResearchStatus {
        code: String,
        #[arg(long)]
        status: String,
    },
    /// 批量更新实盘或暂停策略（写，按去重后的策略数计费，不重试）
    Refresh {
        #[arg(value_name = "CODE", required = true, num_args = 1..=500)]
        codes: Vec<String>,
    },
    /// 兼容单策略刷新端点
    #[command(name = "refresh-one")]
    RefreshOne { code: String },
    /// 查询当前用户最近一次实盘更新任务
    #[command(name = "refresh-active")]
    RefreshActive,
    /// 批量登记策略进实盘库（写，不重试）：POST /research/strategy-imports
    /// 给文件参数时一次上传 1–100 份 JSON/TOML；不传文件时从 stdin 读一份。
    /// JSON 走 `strategy definition <code>` 的输出形态，由 CLI 转成 TOML 再上传。
    /// ⚠️ 这不是研究流程的入口——它不跑回测，策略直接进实盘库（暂停态）且没有任何
    /// 样本内外指标。只用于克隆/迁移**已经验证过**的策略。
    Register {
        /// 待登记的 JSON/TOML 文件；不传则读取 stdin（单份定义）
        #[arg(value_name = "FILE")]
        files: Vec<PathBuf>,
    },
    /// 写用户笔记（写，不重试）：PATCH /research/strategies/{code}/memo
    /// 笔记内容从 stdin 读（长文本/换行不必在 shell 里转义）；清除已有笔记要显式 `--clear`。
    Memo {
        code: String,
        /// 清除已有笔记（写入空串）。给了这个就不读 stdin。
        #[arg(long)]
        clear: bool,
    },
    /// 加标签（写）：POST /research/strategies/{code}/tags
    #[command(name = "tag-add")]
    TagAdd {
        code: String,
        #[arg(long)]
        tag: String,
    },
    /// 删标签（写）：DELETE /research/strategies/{code}/tags/{tag}
    #[command(name = "tag-rm")]
    TagRm { code: String, tag: String },
}

#[derive(Subcommand)]
enum ExperimentCmd {
    /// 列表（读，分页/筛选）：GET /research/experiments
    List {
        #[arg(long, default_value_t = 1)]
        page: u32,
        #[arg(long = "page-size", default_value_t = 20)]
        page_size: u32,
        #[arg(long)]
        q: Option<String>,
        #[arg(long)]
        freq: Option<String>,
        #[arg(long)]
        pending_only: bool,
    },
    /// 概览（读）：GET /research/experiments/{id}
    Get { id: String },
    /// 候选策略（读）：GET /research/experiments/{id}/strategies
    Strategies {
        id: String,
        #[arg(long)]
        page: Option<u32>,
        #[arg(long = "page-size")]
        page_size: Option<u32>,
    },
    /// 单个候选策略完整研究产出
    Strategy { id: String, code: String },
    /// 候选关键交易
    Trades {
        id: String,
        code: String,
        #[arg(long)]
        year: Option<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    /// 候选交易 K 线
    Kline {
        id: String,
        code: String,
        kline_key: String,
    },
    /// 评审矩阵（读）：GET /research/experiments/{id}/review-matrix
    #[command(name = "review-matrix")]
    ReviewMatrix { id: String },
    /// 候选回测快照绩效（读）：GET /research/experiments/{id}/strategies/{code}/performance-report
    /// 毕业来源实验的五腿曲线 + 归一化 + 评审结论（source=backtest_snapshot）。
    /// ⚠️ 全量响应可达 MB 级，agent 省上下文优先 --chart-rows。
    #[command(name = "performance-report")]
    PerformanceReport {
        id: String,
        code: String,
        /// 输出前端同款图表行（区间 rebase + 超额腿派生 + 缩放/年化摘要）而非原样 JSON
        #[arg(long = "chart-rows")]
        chart_rows: bool,
        /// 可见区间起点 YYYY-MM-DD（含端点；各腿 rebase 到该日）
        #[arg(long)]
        from: Option<String>,
        /// 可见区间终点 YYYY-MM-DD（含端点）
        #[arg(long)]
        to: Option<String>,
    },
    /// 删除未入库候选（写，不重试）：DELETE /research/experiments/{id}/strategies/{code}
    Delete { id: String, code: String },
    // 独立动词，**不是**把上面那条的 `code` 改成可选：两者位置参数只差一个，
    // 合并的话 agent 少传一个 code 就从「删一个候选」静默升级成「删掉整次探索」，
    // 而且不可逆——正是那种「错误被伪装成合法结果」的形状。
    /// 删整次探索执行（写，物理删，不重试）：DELETE /research/experiments/{id}
    #[command(name = "delete-run")]
    DeleteRun {
        id: String,
        /// 越过「目录最近有写入」软护栏；对「实盘更新任务正在运行」无效（那条硬拒绝）
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum PromoteCmd {
    /// 保存入库（写，触 FC 实时结果预热，不重试；受理后消费候选产物）
    Start {
        id: String,
        code: String,
        /// 顺带写入用户笔记。⚠️ 后端**只在本次真的新插入时**写入：该策略若已在实盘库里
        /// （promote 复用已有记录），这个 memo 会被静默忽略、不报错。要改已入库策略的
        /// 笔记请用 `skz strategy memo <code>`。
        #[arg(long)]
        memo: Option<String>,
    },
    /// 轮询 promote 终态（读）：GET /research/promotions/{promotion_id}
    Get { promotion_id: String },
}

#[derive(Subcommand)]
enum GiftCmd {
    /// 发赠予码（写，不重试）：POST /research/gifts
    ///
    /// ⚠️ 码本身就是这些资产的访问凭证：拿到码的人不需要别的授权就能领取，
    /// 且**发出即不可撤回地披露**（`revoke` 只挡得住还没领的人）。
    Create {
        /// problem | factor-route | strategy
        #[arg(long = "asset-type", value_parser = ["problem", "factor-route", "strategy"])]
        asset_type: String,
        /// 要赠予的资产编号，可重复传，1～10 条（重复项会去重）
        #[arg(long = "asset", value_name = "CODE")]
        asset: Vec<String>,
        /// 允许领取的**去重人数**上限，1～100（同一人重复领取幂等，不多占名额）
        #[arg(long = "max-claims")]
        max_claims: u32,
        /// 有效期天数，仅 1 / 3 / 7
        #[arg(long = "ttl-days", default_value_t = 3)]
        ttl_days: u8,
    },
    /// 我发出的完整历史（读，含 active/revoked/expired）：GET /research/gifts
    List,
    /// 我已领取的赠予历史（读）：GET /research/gifts/received
    Received,
    /// 撤回自己发出的码（写，不重试）：POST /research/gifts/revoke
    Revoke { gift_code: String },
    /// 领取前预览（读，零副作用）：POST /research/gifts/preview
    Preview { gift_code: String },
    /// 领取（写，不重试）：POST /research/gifts/claim；后续操作使用返回的 `target_code`
    Claim { gift_code: String },
}

#[derive(Subcommand)]
enum PortfolioCmd {
    /// 与前端新建组合相同的 Agent 构建流程
    Build {
        #[command(subcommand)]
        action: PortfolioBuildCmd,
    },
    /// 组合库列表（读，无查询参数，永远全量）：GET /research/portfolios
    List,
    /// 组合详情（读）：GET /research/portfolios/{code}
    Get { code: String },
    /// 读取已保存的组合 TOML 原文（读）：GET /research/portfolios/{code}/config
    Config { code: String },
    /// 最新已落盘目标持仓（无缓存）：GET /research/portfolios/{code}/positions/latest
    #[command(name = "latest-positions")]
    LatestPositions { code: String },
    /// 组合持仓风险（只读已生成数据，不触发计算）
    PositionRisk {
        code: String,
        /// 起始日期 YYYY-MM-DD（含边界）
        #[arg(long)]
        sdt: Option<String>,
        /// 截止日期 YYYY-MM-DD（含边界）
        #[arg(long)]
        edt: Option<String>,
        /// 时间粒度；省略时沿用后端默认 raw
        #[arg(long, value_parser = ["raw", "daily"])]
        granularity: Option<String>,
    },
    /// 组合 HTML 报告，以 JSON 字符串字段返回
    Report { code: String },
    /// 最近一次刷新任务状态
    #[command(name = "refresh-status")]
    RefreshStatus { code: String },
    /// 用已保存配置刷新组合绩效（写，触发 FC，不重试）：POST /research/portfolios/{code}/refresh
    Refresh { code: String },
    /// 修改组合生命周期状态，带期望原状态防并发覆盖
    Status {
        code: String,
        #[arg(long = "expected-status")]
        expected_status: String,
        #[arg(long)]
        status: String,
    },
    /// 删除组合
    Delete { code: String },
    /// 建组合（写，触发 FC 组合优化，扣费，不重试）：从 stdin 读完整 JSON 或 portfolio.toml，
    /// POST /research/portfolios，返回 {portfolio_code,status:"pending"}
    Create,
}

#[derive(Subcommand)]
enum PortfolioBuildCmd {
    /// 可选择的市场、研究问题、策略目录
    Catalog,
    /// 从 stdin JSON 提交构建目标及范围（付费，不重试）
    Start,
    /// 最近一次任务；返回 running 不表示完成
    Latest,
    /// 未读或运行中的任务
    Notice,
    /// 按 runId 查询；needs_review 要求检查结果，requirements_unmet 表示目标未满足
    Get { id: String },
    /// 查询构建历史
    History {
        #[arg(long, default_value_t = 0)]
        offset: u32,
        #[arg(long, default_value_t = 20)]
        limit: u32,
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        status: Option<String>,
    },
    /// 标记已读（写，不重试）
    Read { id: String },
}

#[derive(Subcommand)]
enum MarketDataCmd {
    /// 期货 888/999 当前合约解析
    #[command(name = "future-contracts")]
    FutureContracts {
        #[command(subcommand)]
        action: FutureContractsCmd,
    },
}

#[derive(Subcommand)]
enum FutureContractsCmd {
    /// 批量解析当前 CTP 合约；最多 100 个 symbol
    Resolve {
        #[arg(value_name = "SYMBOL", num_args = 1..=100)]
        symbols: Vec<String>,
    },
}

#[derive(Subcommand)]
enum AuthCmd {
    /// 浏览器 OAuth 登录；保存命名身份，之后用 --id 或 auth use 选择身份
    Login {
        identity: String,
        /// 本地账户标签；缺省与 identity 同名
        #[arg(long)]
        account: Option<String>,
        #[arg(
            long,
            conflicts_with = "allow_write",
            required_unless_present = "allow_write"
        )]
        read_only: bool,
        #[arg(long, conflicts_with = "read_only")]
        allow_write: bool,
        #[arg(long)]
        replace: bool,
        /// 自动打开浏览器；默认只输出授权链接
        #[arg(long, conflicts_with = "no_browser")]
        browser: bool,
        /// 显式只输出授权链接（默认行为，保留兼容）
        #[arg(long, conflicts_with = "browser")]
        no_browser: bool,
        /// 等待本机浏览器回调的秒数（1～600）
        #[arg(long, default_value_t = 180)]
        timeout: u64,
    },
    /// 兼容旧版：从 stdin 覆盖 default 身份并设为默认
    Set,
    /// 添加命名身份；token 从 stdin 读取
    Add {
        identity: String,
        /// 账户归属；缺省与 identity 同名
        #[arg(long)]
        account: Option<String>,
        /// 本地强制只读，所有写/触发请求均不发送
        #[arg(
            long,
            conflicts_with = "allow_write",
            required_unless_present = "allow_write"
        )]
        read_only: bool,
        /// 允许 CLI 发写请求；实际权限仍以后端 key scope 为准
        #[arg(long, conflicts_with = "read_only")]
        allow_write: bool,
        /// 显式覆盖同名身份
        #[arg(long)]
        replace: bool,
    },
    /// 列出全部身份及当前默认身份（不打印 token）
    List,
    /// 设置机器级持久默认身份
    Use { identity: String },
    /// 删除命名身份；若它是默认身份则同时清空默认选择
    Remove { identity: String },
    /// 报告当前身份与最终只读状态（JSON，不打印 token）
    Status,
    /// 兼容旧版：只删除 default 身份
    Unset,
}

#[derive(serde::Serialize)]
struct ErrorEnvelope<'a> {
    error: &'a ErrorBody,
}

fn main() {
    install_panic_hook();
    std::process::exit(run());
}

fn run() -> i32 {
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => return handle_clap_error(e),
    };
    let identity = cli.selected_identity.clone();
    match dispatch(cli) {
        Ok(()) => 0,
        Err(err) => {
            emit_error(&err, identity.as_deref());
            err.exit_code()
        }
    }
}

/// clap 分派：显式 --help / --version → stdout + exit 0；真错误 → JSON + exit 2。
fn handle_clap_error(e: clap::Error) -> i32 {
    use clap::error::ErrorKind as Ck;
    match e.kind() {
        Ck::DisplayHelp | Ck::DisplayVersion => {
            let _ = e.print();
            0
        }
        _ => {
            let rendered = e.render().to_string();
            let msg = rendered.lines().next().unwrap_or("参数错误").to_string();
            emit_error(&Error::Args(msg), None);
            2
        }
    }
}

fn dispatch(cli: Cli) -> Result<(), Error> {
    if cli.version {
        emit_value(
            // 契约版本单处定义，plugin receipt 与 --version 使用同一个值。
            &serde_json::json!({ "cli": env!("CARGO_PKG_VERSION"), "contract": plugin::CONTRACT }),
            false,
        );
        return Ok(());
    }

    let Cli {
        pretty,
        command,
        selected_identity,
        ..
    } = cli;
    let command = command.ok_or_else(|| Error::Args("缺少子命令；见 `skz --help`".to_string()))?;

    let identity = selected_identity.as_deref();
    match command {
        Command::Plugin { action } => run_plugin(action, pretty),
        Command::Auth { action } => run_auth(action, identity),
        Command::Youpu { action } => youpu::dispatch(action, pretty, identity),
        Command::Markets => {
            let client = make_client(identity)?;
            let data = retry::with_retry(|| client.markets())?;
            emit_value(&data, pretty);
            Ok(())
        }
        Command::Symbols {
            market,
            keyword,
            page,
            size,
        } => {
            validate_page_size(page, size)?;
            if let Some(k) = &keyword
                && k.is_empty()
            {
                return Err(Error::Args("keyword 不得为空字符串".to_string()));
            }
            let client = make_client(identity)?;
            let data = retry::with_retry(|| {
                client.symbols(market.as_deref(), keyword.as_deref(), page, size)
            })?;
            emit_value(&data, pretty);
            Ok(())
        }
        Command::SymbolNames => {
            let client = make_client(identity)?;
            let data = retry::with_retry(|| client.symbol_names())?;
            emit_value(&data, pretty);
            Ok(())
        }
        Command::MarketData { action } => run_market_data(action, pretty, identity),
        Command::Calendar {
            exchange,
            start,
            end,
            only_open,
        } => {
            if exchange.trim().is_empty() {
                return Err(Error::Args("exchange 不得为空".to_string()));
            }
            if let Some(s) = &start {
                validate_date(s)?;
            }
            if let Some(e) = &end {
                validate_date(e)?;
            }
            if let (Some(s), Some(e)) = (&start, &end)
                && s > e
            {
                return Err(Error::Args("start 必须 <= end".to_string()));
            }
            let client = make_client(identity)?;
            let data = retry::with_retry(|| {
                client.calendar(&exchange, start.as_deref(), end.as_deref(), only_open)
            })?;
            emit_value(&data, pretty);
            Ok(())
        }
        Command::WorkbuddyDesktop { interactive } => {
            emit_value(&plugin::resolve_workbuddy_desktop(interactive)?, pretty);
            Ok(())
        }
        Command::WorkbuddySetup { action } => {
            emit_value(&plugin::workbuddy_setup(&action)?, pretty);
            Ok(())
        }
        Command::Route { action } => run_route(action, pretty, identity),
        Command::Problem { action } => run_problem(action, pretty, identity),
        Command::Mine { action } => run_mine(action, pretty, identity),
        Command::Explore { action } => run_explore(action, pretty, identity),
        Command::Factor { action } => run_factor(action, pretty, identity),
        Command::FactorRoutes { action } => run_factor_routes(action, pretty, identity),
        Command::Mining { action } => run_mining(action, pretty, identity),
        Command::Strategy { action } => run_strategy(action, pretty, identity),
        Command::Experiment { action } => run_experiment(action, pretty, identity),
        Command::Promote { action } => run_promote(action, pretty, identity),
        Command::Gift { action } => run_gift(action, pretty, identity),
        Command::Portfolio { action } => run_portfolio(action, pretty, identity),
        Command::Wallet { action } => run_wallet(action, pretty, identity),
        Command::LlmConfig { action } => run_llm_config(action, pretty, identity),
        Command::Task { action } => run_task(action, pretty, identity),
        Command::Stats { action } => run_stats(action, pretty, identity),
        Command::WorkerTask { action } => run_worker_task(action, pretty, identity),
        Command::WorkspaceStatus => {
            let client = make_client(identity)?;
            let data = retry::with_retry(|| client.workspace_status())?;
            emit_value(&data, pretty);
            Ok(())
        }
        Command::Whoami => {
            let client = make_client(identity)?;
            let data = retry::with_retry(|| client.whoami())?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 零 HTTP 调用，不读取服务器配置——跟其它分支的样板代码不一样，别顺手抄过来。
        Command::Update { check, download } => run_update(pretty, check, download),
    }
}

fn run_llm_config(action: LlmConfigCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        LlmConfigCmd::List => {
            let data = retry::with_retry(|| client.llm_configs())?;
            emit_value(&data, pretty);
        }
        LlmConfigCmd::Create => {
            let data = client
                .llm_config_create(&read_stdin_json()?)
                .map_err(|e| e.into_write_unknown("skz llm-config list"))?;
            emit_value(&data, pretty);
        }
        LlmConfigCmd::Update { id } => {
            require_nonempty(&id, "id")?;
            let data = client
                .llm_config_update(&id, &read_stdin_json()?)
                .map_err(|e| e.into_write_unknown("skz llm-config list"))?;
            emit_value(&data, pretty);
        }
        LlmConfigCmd::Probe => {
            let data = client
                .llm_config_probe(&read_stdin_json()?)
                .map_err(|e| e.into_write_unknown("skz llm-config list"))?;
            emit_value(&data, pretty);
        }
        LlmConfigCmd::Delete { id } => {
            require_nonempty(&id, "id")?;
            client
                .llm_config_delete(&id)
                .map_err(|e| e.into_write_unknown("skz llm-config list"))?;
            emit_value(&serde_json::Value::Null, pretty);
        }
    }
    Ok(())
}

fn run_task(action: TaskCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        TaskCmd::Preview => {
            let body = read_stdin_json()?;
            let data = retry::with_retry(|| client.tasks_preview(&body))?;
            emit_value(&data, pretty);
        }
        TaskCmd::Create => {
            let body = read_stdin_json()?;
            let data = client
                .tasks_create(&body)
                .map_err(|e| e.into_write_unknown("skz task list"))?;
            emit_value(&data, pretty);
        }
        TaskCmd::List {
            kind,
            status,
            page,
            size,
        } => {
            validate_page_size(page, size)?;
            let data =
                retry::with_retry(|| client.tasks(kind.as_deref(), status.as_deref(), page, size))?;
            emit_value(&data, pretty);
        }
        TaskCmd::Poll { ids } => {
            validate_task_ids(&ids)?;
            let data = retry::with_retry(|| client.tasks_poll(&ids))?;
            emit_value(&data, pretty);
        }
        TaskCmd::RetryPayment { id } => {
            require_nonempty(&id, "taskId")?;
            client
                .task_retry_payment(&id)
                .map_err(|e| e.into_write_unknown("skz task list"))?;
            emit_value(&serde_json::Value::Null, pretty);
        }
        TaskCmd::Cancel { id } => {
            require_nonempty(&id, "taskId")?;
            client
                .task_cancel(&id)
                .map_err(|e| e.into_write_unknown("skz task list"))?;
            emit_value(&serde_json::Value::Null, pretty);
        }
    }
    Ok(())
}

fn run_stats(action: StatsCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    let (path, query): (String, Vec<(&str, String)>) = match action {
        StatsCmd::FactorSummary => ("/strategy/research-stats/factor-summary".into(), vec![]),
        StatsCmd::FactorRoutes => ("/strategy/research-stats/factor-routes".into(), vec![]),
        StatsCmd::MiningRuns { route_code } => {
            let mut query = vec![];
            if let Some(route_code) = route_code {
                query.push(("routeCode", route_code));
            }
            ("/strategy/research-stats/mining-runs".into(), query)
        }
        StatsCmd::MiningOverview { run_id } => {
            require_nonempty(&run_id, "runId")?;
            (
                format!("/strategy/research-stats/mining-runs/{run_id}/overview"),
                vec![],
            )
        }
        StatsCmd::RouteStats => ("/strategy/research-stats/route-stats".into(), vec![]),
        StatsCmd::ExplorationRuns => ("/strategy/research-stats/exploration-runs".into(), vec![]),
        StatsCmd::DeleteExplorationRun { run_id } => {
            require_nonempty(&run_id, "runId")?;
            client
                .research_stats_delete_exploration(&run_id)
                .map_err(|e| e.into_write_unknown("skz stats exploration-runs"))?;
            emit_value(&serde_json::Value::Null, pretty);
            return Ok(());
        }
    };
    let data = retry::with_retry(|| client.research_stats(&path, &query))?;
    emit_value(&data, pretty);
    Ok(())
}

fn run_worker_task(
    action: WorkerTaskCmd,
    pretty: bool,
    identity: Option<&str>,
) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        WorkerTaskCmd::List => {
            let data = retry::with_retry(|| client.worker_tasks())?;
            emit_value(&data, pretty);
        }
        WorkerTaskCmd::Get { id } => {
            require_nonempty(&id, "id")?;
            let data = retry::with_retry(|| client.worker_task_get(&id))?;
            emit_value(&data, pretty);
        }
        WorkerTaskCmd::Create => {
            let data = client
                .worker_task_create(&read_stdin_json()?)
                .map_err(|e| e.into_write_unknown("skz worker-task list"))?;
            emit_value(&data, pretty);
        }
    }
    Ok(())
}

fn run_wallet(action: WalletCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    match action {
        WalletCmd::Balance => {
            let client = make_client(identity)?;
            let data = retry::with_retry(|| client.wallet_summary())?;
            emit_value(&data, pretty);
            Ok(())
        }
        WalletCmd::Costs => {
            emit_value(&WalletCosts::current(), pretty);
            Ok(())
        }
        WalletCmd::Check { operation, qty } => {
            if qty == 0 {
                return Err(Error::Args("qty 必须大于 0".to_string()));
            }
            let unit_price_cent = operation.unit_price_cent();
            let required_cent = unit_price_cent
                .checked_mul(i64::from(qty))
                .ok_or_else(|| Error::Args("qty 过大，费用计算溢出".to_string()))?;
            let client = make_client(identity)?;
            let wallet = retry::with_retry(|| client.wallet_summary())?;
            if wallet.cash.currency != "CNY" {
                return Err(Error::Internal(format!(
                    "钱包币种必须为 CNY，当前为 {:?}",
                    wallet.cash.currency
                )));
            }
            let available_cent = wallet.total_available_cent;
            let affordable = available_cent >= required_cent;
            let data = WalletCheck {
                operation,
                qty,
                unit_price_cent,
                required_cent,
                available_cent,
                affordable,
                shortfall_cent: required_cent.saturating_sub(available_cent).max(0),
                currency: wallet.cash.currency,
                pricing_source: "cli",
            };
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

// ── 策略业务分派 ────────────────────────────────────────────────
// 约定：读命令（含 poll）走 `retry::with_retry`；写/触发命令**直接调用不重试**
// （无幂等保证、触发即扣费）。

fn run_route(action: RouteCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写：不重试
        RouteCmd::Create => {
            let body = read_stdin_json()?;
            let data = client
                .create_route(&body)
                .map_err(|e| e.into_write_unknown("skz factor-routes list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        RouteCmd::Adopted => {
            let data = retry::with_retry(|| client.adopted_routes())?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_problem(action: ProblemCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写：不重试
        ProblemCmd::Create => {
            let body = read_stdin_json()?;
            validate_problem_symbols(&body)?;
            let data = client
                .create_problem(&body)
                .map_err(|e| e.into_write_unknown("skz problem list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        ProblemCmd::Meta => {
            let data = retry::with_retry(|| client.problem_meta())?;
            emit_value(&data, pretty);
            Ok(())
        }
        ProblemCmd::List {
            q,
            dataset,
            freq,
            source,
            problem_type,
            with_summary,
            page,
            page_size,
            sort,
            order,
        } => {
            validate_page_size_max(page.unwrap_or(1), page_size.unwrap_or(20), 200)?;
            let mut query: Vec<(&str, String)> = vec![];
            push_opt(&mut query, "q", &q);
            push_opt(&mut query, "dataset", &dataset);
            push_opt(&mut query, "freq", &freq);
            push_opt(&mut query, "source", &source);
            push_opt(&mut query, "problem_type", &problem_type);
            if with_summary {
                query.push(("with_summary", "true".into()));
            }
            if let Some(page) = page {
                query.push(("page", page.to_string()));
            }
            if let Some(size) = page_size {
                query.push(("page_size", size.to_string()));
            }
            push_opt(&mut query, "sort", &sort);
            push_opt(&mut query, "order", &order);
            let data = retry::with_retry(|| client.problem_list(&query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ProblemCmd::Get { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.problem_get(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试。超时后按 code 查询，确认问题是否仍存在。
        ProblemCmd::Delete { code } => {
            require_nonempty(&code, "code")?;
            let data = client
                .problem_delete(&code)
                .map_err(|e| e.into_write_unknown("skz problem get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

// ── 研究面：策略实盘（读 + 实盘写）/ 实验 / promote ────────────

fn run_strategy(action: StrategyCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        StrategyCmd::List {
            status,
            route,
            q,
            sort,
            order,
            with_metrics,
            page,
            page_size,
        } => {
            validate_page_size_max(page, page_size, 1000)?;
            validate_strategy_list_status(status.as_deref())?;
            let mut query: Vec<(&str, String)> = vec![
                ("page", page.to_string()),
                ("page_size", page_size.to_string()),
            ];
            push_opt(&mut query, "status", &status);
            push_opt(&mut query, "route", &route);
            push_opt(&mut query, "q", &q);
            push_opt(&mut query, "sort", &sort);
            push_opt(&mut query, "order", &order);
            if with_metrics {
                query.push(("with_metrics", "true".to_string()));
            }
            let data = retry::with_retry(|| client.strategy_list(&query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Get {
            code,
            require_memo,
            require_tags,
        } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| {
                if require_memo || require_tags {
                    client.strategy_get_require_fields(&code, require_memo, require_tags)
                } else {
                    client.strategy_get(&code)
                }
            })?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Metrics { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_metrics(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Nav { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_nav(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Segments { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_segments(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Periodic { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_periodic(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Positions { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_positions(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::SymbolReturns {
            code,
            symbol,
            from,
            to,
            page,
            page_size,
        } => {
            require_nonempty(&code, "code")?;
            validate_date_flags(from.as_deref(), to.as_deref())?;
            validate_page_size_max(page, page_size, 5000)?;
            if symbol
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                return Err(Error::Args("--symbol 不得为空或只含空白".to_string()));
            }
            let mut query = vec![
                ("page", page.to_string()),
                ("page_size", page_size.to_string()),
            ];
            push_opt(&mut query, "symbol", &symbol);
            push_opt(&mut query, "start_date", &from);
            push_opt(&mut query, "end_date", &to);
            let data = retry::with_retry(|| client.strategy_symbol_returns(&code, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::LatestPositions { weight_type } => {
            let data = retry::with_retry(|| client.strategy_latest_positions(&weight_type))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::CachedLatestPositions { weight_type } => {
            let data = retry::with_retry(|| client.strategy_cached_latest_positions(&weight_type))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::RecentEval { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_recent_eval(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Definition { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.strategy_definition(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Trades { code, year, kind } => {
            require_nonempty(&code, "code")?;
            validate_trade_kind(kind.as_deref())?;
            let mut query: Vec<(&str, String)> = vec![];
            push_opt(&mut query, "year", &year);
            push_opt(&mut query, "kind", &kind);
            let data = retry::with_retry(|| client.strategy_trades(&code, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Kline { code, kline_key } => {
            require_nonempty(&code, "code")?;
            require_nonempty(&kline_key, "kline_key")?;
            let data = retry::with_retry(|| client.strategy_kline(&code, &kline_key))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::LiveAnalysis {
            code,
            chart_rows,
            from,
            to,
        } => {
            require_nonempty(&code, "code")?;
            validate_date_flags(from.as_deref(), to.as_deref())?;
            let data = retry::with_retry(|| client.strategy_live_analysis(&code))?;
            if chart_rows {
                emit_value(
                    &skz::chart::live_analysis_chart(&data, from.as_deref(), to.as_deref()),
                    pretty,
                );
            } else {
                emit_value(&data, pretty);
            }
            Ok(())
        }
        // 写：不重试
        StrategyCmd::Status { code, status } => {
            require_nonempty(&code, "code")?;
            validate_live_status(&status)?;
            let data = client
                .strategy_status(&code, &status)
                .map_err(|e| e.into_write_unknown("skz strategy get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::ResearchStatus { code, status } => {
            require_nonempty(&code, "code")?;
            validate_live_status(&status)?;
            let data = client
                .strategy_research_status(&code, &status)
                .map_err(|e| e.into_write_unknown("skz strategy get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Refresh { codes } => {
            let codes = normalize_refresh_codes(codes)?;
            preflight_strategy_refresh(&client, &codes)?;
            let data = client
                .strategy_refresh(&codes)
                .map_err(|e| e.into_write_unknown("skz strategy refresh-active"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::RefreshOne { code } => {
            require_nonempty(&code, "code")?;
            preflight_strategy_refresh(&client, std::slice::from_ref(&code))?;
            let data = client
                .strategy_refresh_one(&code)
                .map_err(|e| e.into_write_unknown("skz strategy refresh-active"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::RefreshActive => {
            let data = retry::with_retry(|| client.strategy_refresh_active())?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Register { files } => {
            let tomls = read_strategy_tomls(&files)?;
            let data = client
                .strategy_register(&tomls)
                .map_err(|e| e.into_write_unknown("skz strategy list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::Memo { code, clear } => {
            require_nonempty(&code, "code")?;
            let memo = if clear {
                String::new()
            } else {
                read_stdin_memo()?
            };
            let data = client
                .strategy_memo(&code, &memo)
                .map_err(|e| e.into_write_unknown("skz strategy get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::TagAdd { code, tag } => {
            require_nonempty(&code, "code")?;
            require_nonempty(&tag, "tag")?;
            let data = client
                .strategy_tag_add(&code, &tag)
                .map_err(|e| e.into_write_unknown("skz strategy get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        StrategyCmd::TagRm { code, tag } => {
            require_nonempty(&code, "code")?;
            require_nonempty(&tag, "tag")?;
            let data = client
                .strategy_tag_rm(&code, &tag)
                .map_err(|e| e.into_write_unknown("skz strategy get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_experiment(
    action: ExperimentCmd,
    pretty: bool,
    identity: Option<&str>,
) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        ExperimentCmd::List {
            page,
            page_size,
            q,
            freq,
            pending_only,
        } => {
            validate_page_size_max(page, page_size, 100)?;
            let mut query = vec![
                ("page", page.to_string()),
                ("page_size", page_size.to_string()),
            ];
            push_opt(&mut query, "q", &q);
            push_opt(&mut query, "freq", &freq);
            if pending_only {
                query.push(("pending_only", "true".into()));
            }
            let data = retry::with_retry(|| client.experiment_list_query(&query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::Get { id } => {
            require_nonempty(&id, "id")?;
            let data = retry::with_retry(|| client.experiment_get(&id))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::Strategies {
            id,
            page,
            page_size,
        } => {
            require_nonempty(&id, "id")?;
            validate_page_size_max(page.unwrap_or(1), page_size.unwrap_or(20), 200)?;
            let mut query = Vec::new();
            if let Some(page) = page {
                query.push(("page", page.to_string()));
            }
            if let Some(size) = page_size {
                query.push(("page_size", size.to_string()));
            }
            let data = retry::with_retry(|| client.experiment_strategies_query(&id, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::Strategy { id, code } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.experiment_strategy_get(&id, &code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::Trades {
            id,
            code,
            year,
            kind,
        } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            validate_trade_kind(kind.as_deref())?;
            let mut query = vec![];
            push_opt(&mut query, "year", &year);
            push_opt(&mut query, "kind", &kind);
            let data = retry::with_retry(|| client.experiment_strategy_trades(&id, &code, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::Kline {
            id,
            code,
            kline_key,
        } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            require_nonempty(&kline_key, "kline_key")?;
            let data =
                retry::with_retry(|| client.experiment_strategy_kline(&id, &code, &kline_key))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::ReviewMatrix { id } => {
            require_nonempty(&id, "id")?;
            let data = retry::with_retry(|| client.experiment_review_matrix(&id))?;
            emit_value(&data, pretty);
            Ok(())
        }
        ExperimentCmd::PerformanceReport {
            id,
            code,
            chart_rows,
            from,
            to,
        } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            validate_date_flags(from.as_deref(), to.as_deref())?;
            let data = retry::with_retry(|| client.experiment_performance_report(&id, &code))?;
            if chart_rows {
                emit_value(
                    &skz::chart::performance_report_chart(&data, from.as_deref(), to.as_deref())
                        .map_err(Error::Internal)?,
                    pretty,
                );
            } else {
                emit_value(&data, pretty);
            }
            Ok(())
        }
        // 写：不重试。超时后用候选清单确认 code 是否仍存在。
        ExperimentCmd::Delete { id, code } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            let data = client
                .experiment_delete_strategy(&id, &code)
                .map_err(|e| e.into_write_unknown("skz experiment strategies <id>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试。超时后用实验清单确认这次探索是否还在。
        ExperimentCmd::DeleteRun { id, force } => {
            require_nonempty(&id, "id")?;
            let data = client
                .experiment_delete_run(&id, force)
                .map_err(|e| e.into_write_unknown("skz experiment list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_promote(action: PromoteCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写：不重试（触发即扣算力）
        PromoteCmd::Start { id, code, memo } => {
            require_nonempty(&id, "id")?;
            require_nonempty(&code, "code")?;
            let memo = memo.map(validate_memo_arg).transpose()?;
            let data = client
                .promote_start(&id, &code, memo.as_deref())
                .map_err(|e| e.into_write_unknown("skz strategy list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PromoteCmd::Get { promotion_id } => {
            require_nonempty(&promotion_id, "promotion_id")?;
            let data = retry::with_retry(|| client.promotion_get(&promotion_id))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

/// 赠予码形态：32 位小写十六进制。后端把形态不对的码一律当「不存在」（404，故意不区分
/// 「格式对但不存在」，免得成为探测口），到 CLI 这边是 exit 2；本地先拦一道只是把
/// 「手滑贴少了几位」和「码真的过期了」分开，省一次往返，不改变 action。
fn validate_gift_code(code: &str) -> Result<(), Error> {
    let ok = code.len() == 32
        && code
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
    if ok {
        Ok(())
    } else {
        Err(Error::Args(format!(
            "gift_code 必须是 32 位小写十六进制串，当前: {code:?}"
        )))
    }
}

fn run_gift(action: GiftCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写：不重试。三个上限都是**固定枚举/值域**，不随账号和时间变，所以本地枚举、
        // 不为它发网络（见 CLAUDE.md「本地校验 vs 免费读预检」）。资产编号是否存在
        // 交后端判断——那是动态值域，且后端会明确报 422，不是静默失败。
        GiftCmd::Create {
            asset_type,
            asset,
            max_claims,
            ttl_days,
        } => {
            let mut codes: Vec<String> = Vec::new();
            for raw in &asset {
                let code = raw.trim();
                if code.is_empty() {
                    return Err(Error::Args("--asset 不能是空串".to_string()));
                }
                if !codes.iter().any(|c| c == code) {
                    codes.push(code.to_string());
                }
            }
            if codes.is_empty() {
                return Err(Error::Args("至少用 --asset 指定一项投研资产".to_string()));
            }
            if codes.len() > 10 {
                return Err(Error::Args(format!(
                    "一个赠予码最多打包 10 项资产，去重后当前 {} 项",
                    codes.len()
                )));
            }
            if max_claims == 0 || max_claims > 100 {
                return Err(Error::Args(
                    "--max-claims 须在 1～100 之间（按去重人数计）".to_string(),
                ));
            }
            if !matches!(ttl_days, 1 | 3 | 7) {
                return Err(Error::Args("--ttl-days 仅支持 1 / 3 / 7".to_string()));
            }
            let asset_type = match asset_type.as_str() {
                "problem" => GiftAssetType::Problem,
                "factor-route" => GiftAssetType::FactorRoute,
                "strategy" => GiftAssetType::Strategy,
                _ => unreachable!("clap validates asset type"),
            };
            let data = client
                .gift_create(asset_type, &codes, max_claims, ttl_days)
                .map_err(|e| e.into_write_unknown("skz gift list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        GiftCmd::List => {
            let data = retry::with_retry(|| client.gift_list())?;
            emit_value(&data, pretty);
            Ok(())
        }
        GiftCmd::Received => {
            let data = retry::with_retry(|| client.gift_received())?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试。超时后用 `gift list` 看这个码还在不在。
        GiftCmd::Revoke { gift_code } => {
            validate_gift_code(&gift_code)?;
            let data = client
                .gift_revoke(&gift_code)
                .map_err(|e| e.into_write_unknown("skz gift list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试。零副作用，领取前该先跑它。
        GiftCmd::Preview { gift_code } => {
            validate_gift_code(&gift_code)?;
            let data = retry::with_retry(|| client.gift_preview(&gift_code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试。后端对同一用户幂等（领过原样回放），但幂等写也不开重试的口子——
        // 规则的价值全在零例外（同 `strategy memo`）。超时后用 preview 的
        // `claim_status` / `resumable` 查证，比按原编号翻资产库准确。
        GiftCmd::Claim { gift_code } => {
            validate_gift_code(&gift_code)?;
            let data = client
                .gift_claim(&gift_code)
                .map_err(|e| e.into_write_unknown("skz gift preview <gift_code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_portfolio(action: PortfolioCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        PortfolioCmd::Build { action } => run_portfolio_build(&client, action, pretty),
        PortfolioCmd::List => {
            let data = retry::with_retry(|| client.portfolio_list())?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Get { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.portfolio_get(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Config { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.portfolio_config(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::LatestPositions { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.portfolio_latest_positions(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::PositionRisk {
            code,
            sdt,
            edt,
            granularity,
        } => {
            require_nonempty(&code, "code")?;
            for date in [&sdt, &edt].into_iter().flatten() {
                validate_date(date)?;
            }
            if let (Some(start), Some(end)) = (&sdt, &edt)
                && start > end
            {
                return Err(Error::Args("--sdt 不得晚于 --edt".into()));
            }
            let mut query = Vec::new();
            push_opt(&mut query, "sdt", &sdt);
            push_opt(&mut query, "edt", &edt);
            push_opt(&mut query, "granularity", &granularity);
            let data = retry::with_retry(|| client.portfolio_position_risk(&code, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Report { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.portfolio_report(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::RefreshStatus { code } => {
            require_nonempty(&code, "code")?;
            let data = retry::with_retry(|| client.portfolio_refresh_status(&code))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Refresh { code } => {
            require_nonempty(&code, "code")?;
            let data = client
                .portfolio_refresh(&code)
                .map_err(|e| e.into_write_unknown("skz portfolio refresh-status <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Status {
            code,
            expected_status,
            status,
        } => {
            require_nonempty(&code, "code")?;
            validate_live_status(&expected_status)?;
            validate_live_status(&status)?;
            let data = client
                .portfolio_status(&code, &expected_status, &status)
                .map_err(|e| e.into_write_unknown("skz portfolio get <code>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        PortfolioCmd::Delete { code } => {
            require_nonempty(&code, "code")?;
            let data = client
                .portfolio_delete(&code)
                .map_err(|e| e.into_write_unknown("skz portfolio list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试（触发即扣 FC 算力）
        PortfolioCmd::Create => {
            let body = read_portfolio_config()?;
            let (portfolio_code, candidate_strategies) = portfolio_create_identity(&body)?;
            preflight_portfolio_create(&client, &portfolio_code, &candidate_strategies)?;
            let data = client
                .portfolio_create(&body)
                .map_err(|e| e.into_write_unknown("skz portfolio list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_portfolio_build(
    client: &Client,
    action: PortfolioBuildCmd,
    pretty: bool,
) -> Result<(), Error> {
    match action {
        PortfolioBuildCmd::Catalog => emit_value(
            &retry::with_retry(|| client.portfolio_build_catalog())?,
            pretty,
        ),
        PortfolioBuildCmd::Latest => emit_value(
            &retry::with_retry(|| client.portfolio_build_latest())?,
            pretty,
        ),
        PortfolioBuildCmd::Notice => emit_value(
            &retry::with_retry(|| client.portfolio_build_notice())?,
            pretty,
        ),
        PortfolioBuildCmd::Get { id } => {
            require_nonempty(&id, "runId")?;
            emit_value(
                &retry::with_retry(|| client.portfolio_build_get(&id))?,
                pretty,
            );
        }
        PortfolioBuildCmd::History {
            offset,
            limit,
            search,
            status,
        } => {
            if !(1..=100).contains(&limit) {
                return Err(Error::Args("limit 必须在 1–100 之间".into()));
            }
            if status.as_deref().is_some_and(|s| {
                ![
                    "running",
                    "needs_review",
                    "requirements_unmet",
                    "failed",
                    "timed_out",
                ]
                .contains(&s)
            }) {
                return Err(Error::Args("不支持的组合构建 status".into()));
            }
            let mut query = vec![("offset", offset.to_string()), ("limit", limit.to_string())];
            if let Some(search) = search {
                query.push(("search", search));
            }
            if let Some(status) = status {
                query.push(("status", status));
            }
            emit_value(
                &retry::with_retry(|| client.portfolio_build_history(&query))?,
                pretty,
            );
        }
        PortfolioBuildCmd::Start => {
            let body =
                serde_json::from_value::<skz::models::portfolio_build::PortfolioBuildRequest>(
                    read_stdin_json()?,
                )
                .map_err(|error| Error::Args(format!("组合 Agent 请求无效: {error}")))?;
            let data = client
                .portfolio_build_start(&body)
                .map_err(|error| error.into_write_unknown("skz portfolio build latest"))?;
            emit_value(&data, pretty);
        }
        PortfolioBuildCmd::Read { id } => {
            require_nonempty(&id, "runId")?;
            let data = client
                .portfolio_build_read(&id)
                .map_err(|error| error.into_write_unknown("skz portfolio build get <runId>"))?;
            emit_value(&data, pretty);
        }
    }
    Ok(())
}

fn run_market_data(
    action: MarketDataCmd,
    pretty: bool,
    identity: Option<&str>,
) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        MarketDataCmd::FutureContracts { action } => match action {
            FutureContractsCmd::Resolve { symbols } => {
                if symbols.iter().any(|symbol| symbol.trim().is_empty()) {
                    return Err(Error::Args("symbol 不得为空或只含空白".to_string()));
                }
                let data = retry::with_retry(|| client.resolve_future_contracts(&symbols))?;
                emit_value(&data, pretty);
                Ok(())
            }
        },
    }
}

fn run_mine(action: MineCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写/触发：不重试
        MineCmd::Start {
            route,
            llm_config,
            allow_llm_probe,
        } => {
            if route.trim().is_empty() {
                return Err(Error::Args("route 不得为空".to_string()));
            }
            if llm_config.as_ref().is_some_and(|id| id.trim().is_empty()) {
                return Err(Error::Args("llm-config 不得为空".to_string()));
            }
            // 免费预检在前：route 无效时先报参数错，别拿额度授权的事去烦用户。
            preflight_route(&client, &route)?;
            if let Some(id) = llm_config.as_deref() {
                authorize_llm_probe(allow_llm_probe)?;
                preflight_llm_config(&client, id)?;
            }
            let data = client
                .trigger_mine_with_config(&route, llm_config.as_deref())
                .map_err(|e| e.into_write_unknown("skz mine runs --status active"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        MineCmd::Runs { status, page, size } => {
            validate_page_size(page, size)?;
            let data =
                retry::with_retry(|| client.strategy_miner_runs(status.as_deref(), page, size))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读（poll，幂等）：重试
        MineCmd::Poll { ids } => {
            validate_run_ids(&ids)?;
            let data = retry::with_retry(|| client.strategy_miner_poll(&ids))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_explore(action: ExploreCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        // 写/触发：不重试
        ExploreCmd::Start {
            problem,
            route,
            conversation_id,
            tool_call_id,
        } => {
            if problem.trim().is_empty() {
                return Err(Error::Args("problem 不得为空".to_string()));
            }
            if route.trim().is_empty() {
                return Err(Error::Args("route 不得为空".to_string()));
            }
            preflight_route(&client, &route)?;
            retry::with_retry(|| client.problem_get(&problem))?;
            let data = client
                .trigger_explore(
                    &problem,
                    &route,
                    conversation_id.as_deref(),
                    tool_call_id.as_deref(),
                )
                .map_err(|e| e.into_write_unknown("skz explore runs --status active"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        ExploreCmd::Get { fc_run_id } => {
            if fc_run_id.trim().is_empty() {
                return Err(Error::Args("fcRunId 不得为空".to_string()));
            }
            let data = retry::with_retry(|| client.explore_get(&fc_run_id))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读：重试
        ExploreCmd::Runs { status, page, size } => {
            validate_page_size(page, size)?;
            let data = retry::with_retry(|| client.explore_runs(status.as_deref(), page, size))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 读（poll，幂等）：重试
        ExploreCmd::Poll { ids } => {
            validate_run_ids(&ids)?;
            let data = retry::with_retry(|| client.explore_poll(&ids))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

// ── 研究面：因子库 / 挖掘成果（含单条与批量软删）────────────

fn run_factor(action: FactorCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        FactorCmd::DeleteBatch => {
            let body: skz::models::factor::DeleteFactorsBody =
                serde_json::from_value(read_stdin_json()?)
                    .map_err(|e| Error::Args(format!("批量软删除参数无效: {e}")))?;
            if body.factor_names.is_empty() || body.factor_names.len() > 1000 {
                return Err(Error::Args("factor_names 必须包含 1 到 1000 项".into()));
            }
            let data = client
                .factor_delete_batch(&body)
                .map_err(|e| e.into_write_unknown("skz factor get <factor_name>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        FactorCmd::Summary => {
            let data = retry::with_retry(|| client.factor_summary())?;
            emit_value(&data, pretty);
            Ok(())
        }
        FactorCmd::List {
            q,
            route,
            engine,
            tag,
            sort,
            order,
            include_deleted,
            page,
            page_size,
        } => {
            validate_page_size_max(page, page_size, 200)?;
            let mut query: Vec<(&str, String)> = vec![
                ("page", page.to_string()),
                ("page_size", page_size.to_string()),
            ];
            push_opt(&mut query, "q", &q);
            push_opt(&mut query, "route", &route);
            push_opt(&mut query, "engine", &engine);
            push_opt(&mut query, "tag", &tag);
            push_opt(&mut query, "sort", &sort);
            push_opt(&mut query, "order", &order);
            if include_deleted {
                query.push(("include_deleted", "true".to_string()));
            }
            let data = retry::with_retry(|| client.factors(&query))?;
            emit_value(&data, pretty);
            Ok(())
        }
        FactorCmd::Get { factor_name } => {
            require_nonempty(&factor_name, "factor_name")?;
            let data = retry::with_retry(|| client.factor_get(&factor_name))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试
        FactorCmd::Delete {
            factor_name,
            reason,
        } => {
            require_nonempty(&factor_name, "factor_name")?;
            let data = client
                .factor_delete(&factor_name, reason.as_deref())
                .map_err(|e| e.into_write_unknown("skz factor get <factor_name>"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_factor_routes(
    action: FactorRoutesCmd,
    pretty: bool,
    identity: Option<&str>,
) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        FactorRoutesCmd::List => {
            let data = retry::with_retry(|| client.factor_routes())?;
            emit_value(&data, pretty);
            Ok(())
        }
        FactorRoutesCmd::Create => {
            let data = client
                .factor_route_create(&read_stdin_json()?)
                .map_err(|e| e.into_write_unknown("skz factor-routes list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        // 写：不重试（`--dry-run` 也不重试——它虽零修改，但走的是 DELETE，
        // 不给它开重试口子，省得以后有人照着这条援引「幂等写可以重试」）。
        // 超时后读回路线、因子（含已软删）和执行；不能仅凭路线消失判断全部成功。
        // failed_mining_runs 非空的实删回执须核验、重新预演并取得一次性续作授权。
        FactorRoutesCmd::Delete {
            code,
            force,
            dry_run,
        } => {
            require_nonempty(&code, "code")?;
            let data = client
                .factor_route_delete(&code, force, dry_run)
                .map_err(|e| e.into_write_unknown("skz factor-routes list"))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_mining(action: MiningCmd, pretty: bool, identity: Option<&str>) -> Result<(), Error> {
    let client = make_client(identity)?;
    match action {
        MiningCmd::Runs { route } => {
            let data = retry::with_retry(|| client.mining_runs(route.as_deref()))?;
            emit_value(&data, pretty);
            Ok(())
        }
        MiningCmd::DeleteRun { run_id, force } => {
            require_nonempty(&run_id, "run_id")?;
            let data = client
                .mining_delete_run(&run_id, force)
                .map_err(|e| e.into_write_unknown("skz mining runs"))?;
            emit_value(&data, pretty);
            Ok(())
        }
        MiningCmd::Overview { run_id } => {
            require_nonempty(&run_id, "run_id")?;
            let data = retry::with_retry(|| client.mining_overview(&run_id))?;
            emit_value(&data, pretty);
            Ok(())
        }
        MiningCmd::Factors {
            run_id,
            q,
            group,
            pos_min,
            sort,
            order,
            page,
            page_size,
        } => {
            require_nonempty(&run_id, "run_id")?;
            validate_page_size_max(page, page_size, 100)?;
            if let Some(group) = group.as_deref() {
                preflight_mining_group(&client, &run_id, group)?;
            }
            let mut query: Vec<(&str, String)> = vec![
                ("page", page.to_string()),
                ("page_size", page_size.to_string()),
            ];
            push_opt(&mut query, "q", &q);
            push_opt(&mut query, "group", &group);
            push_opt(&mut query, "sort", &sort);
            push_opt(&mut query, "order", &order);
            if let Some(pm) = pos_min {
                query.push(("pos_min", pm.to_string()));
            }
            let data = retry::with_retry(|| client.mining_factors(&run_id, &query))?;
            emit_value(&data, pretty);
            Ok(())
        }
    }
}

fn run_auth(action: AuthCmd, identity: Option<&str>) -> Result<(), Error> {
    if identity.is_some() && !matches!(action, AuthCmd::Status) {
        return Err(Error::Args(
            "--id 仅用于业务命令和 auth status；管理身份请使用位置参数".into(),
        ));
    }
    let value = match action {
        AuthCmd::Login {
            identity,
            account,
            read_only,
            allow_write: _,
            replace,
            browser,
            no_browser,
            timeout,
        } => {
            let cfg = Config::new()?;
            let info = skz::oauth::login(skz::oauth::LoginOptions {
                identity: &identity,
                account: account.as_deref(),
                write_policy: if read_only {
                    credentials::WritePolicy::Deny
                } else {
                    credentials::WritePolicy::Allow
                },
                replace,
                no_browser: no_browser || !browser,
                timeout_secs: timeout,
                base_url: &cfg.base_url,
            })?;
            serde_json::to_value(info).map_err(|_| Error::Internal("序列化登录结果失败".into()))?
        }
        AuthCmd::Set => serde_json::to_value(credentials::set_from_stdin()?)
            .map_err(|e| Error::Internal(format!("序列化 auth 结果失败: {e}")))?,
        AuthCmd::Add {
            identity,
            account,
            read_only,
            allow_write: _,
            replace,
        } => {
            let policy = if read_only {
                credentials::WritePolicy::Deny
            } else {
                credentials::WritePolicy::Allow
            };
            serde_json::to_value(credentials::add_from_stdin(
                &identity,
                account.as_deref(),
                policy,
                replace,
            )?)
            .map_err(|e| Error::Internal(format!("序列化 auth 结果失败: {e}")))?
        }
        AuthCmd::List => serde_json::to_value(credentials::list()?)
            .map_err(|e| Error::Internal(format!("序列化 auth 结果失败: {e}")))?,
        AuthCmd::Use { identity } => {
            let selected = credentials::use_identity(&identity)?;
            serde_json::json!({
                "active": selected.name,
                "account": selected.account,
                "writePolicy": selected.write_policy,
                "persistent": true,
            })
        }
        AuthCmd::Status => {
            // `readOnly` 放这里而不是 `--version`：`--version` 描述的是**这个二进制**
            // （`update.rs` 还拿它做升级自检），而只读是**这台机器当下**的策略，属于
            // "我现在能干什么"，跟凭据同一个问题。
            //
            // 这个字段是最终只读状态的唯一验证手段，别删：它同时合并当前身份策略和
            // env 开关；后者变量名打错会静默变成"没设"，必须配完跑一次这条亲眼确认。
            let global_read_only = config::read_only_from_env()?;
            serde_json::to_value(credentials::status_for(identity, global_read_only)?)
                .map_err(|e| Error::Internal(format!("序列化 auth 结果失败: {e}")))?
        }
        AuthCmd::Remove { identity } => credentials::remove(&identity)?,
        AuthCmd::Unset => credentials::unset()?,
    };
    emit_value(&value, false);
    Ok(())
}

/// Plugin 生命周期分派：每次只写一份紧凑 JSON。
fn run_plugin(action: PluginCmd, pretty: bool) -> Result<(), Error> {
    match action {
        PluginCmd::Install { target } => {
            emit_multi(
                &parse_targets(&target)?
                    .into_iter()
                    .map(plugin::install)
                    .collect::<Result<Vec<_>, _>>()?,
                pretty,
            );
            Ok(())
        }
        PluginCmd::Status { target } => {
            emit_multi(
                &parse_targets(&target)?
                    .into_iter()
                    .map(plugin::status)
                    .collect::<Result<Vec<_>, _>>()?,
                pretty,
            );
            Ok(())
        }
        PluginCmd::Upgrade { target } => {
            emit_multi(
                &parse_targets(&target)?
                    .into_iter()
                    .map(plugin::upgrade)
                    .collect::<Result<Vec<_>, _>>()?,
                pretty,
            );
            Ok(())
        }
        PluginCmd::Uninstall { target } => {
            emit_multi(
                &parse_targets(&target)?
                    .into_iter()
                    .map(plugin::uninstall)
                    .collect::<Result<Vec<_>, _>>()?,
                pretty,
            );
            Ok(())
        }
    }
}

/// `run_update` 内部装配用的中间态，不对外输出——避免用一个宽元组在几个分支间传参数。
struct UpdateOutcome {
    attempted: bool,
    updated: Option<bool>,
    cli_after: Option<String>,
    /// 技能 staleness 比对基准：没升级（或确认没变）时是 `env!()` 自己，确认升级后是
    /// 新探测到的版本。`ref_contract` 同理。
    ref_cli: String,
    ref_contract: String,
    /// 确认发生了版本变化 → 刷新要转手给磁盘上的新二进制（`refresh_delegated`）；
    /// 否则当前进程同级的 bundle 仍然权威（`refresh_in_process`）。
    delegate_refresh: bool,
    remediation: Option<serde_json::Value>,
}

/// 自更新：探测渠道 → shell 出升级命令（子进程真失败就 `?` 直接走错误路径，技能核对
/// 不跑——I/O 契约里成功/失败二选一，没有"顺便"报告技能状态的空间，重跑命令会在下次
/// 成功时一并拿到两个事实）→ 成功后重新探测磁盘上的新版本 → 核对本机技能副本新鲜度 →
/// 真终端时问要不要刷新。
fn run_update(pretty: bool, check: bool, download: bool) -> Result<(), Error> {
    let exe = std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .map_err(|e| Error::Internal(format!("无法定位当前可执行文件路径: {e}")))?;
    let channel = update::detect_channel(&exe);
    if channel == update::Channel::WindowsInstaller {
        emit_value(&update::windows_installer(&exe, check, download)?, pretty);
        return Ok(());
    }
    if check || download {
        return Err(Error::Args(
            "--check / --download 仅用于独立 Windows 安装渠道".into(),
        ));
    }
    let post_upgrade_exe = update::post_upgrade_exe(channel, &exe);

    let outcome = match channel {
        update::Channel::Unknown => UpdateOutcome {
            attempted: false,
            updated: Some(false),
            cli_after: None,
            ref_cli: env!("CARGO_PKG_VERSION").to_string(),
            ref_contract: plugin::CONTRACT.to_string(),
            delegate_refresh: false,
            remediation: Some(unknown_channel_remediation()),
        },
        _ => {
            update::upgrade(channel)?;
            match update::probe_version(&post_upgrade_exe) {
                Some(v) if v.cli != env!("CARGO_PKG_VERSION") || v.contract != plugin::CONTRACT => {
                    UpdateOutcome {
                        attempted: true,
                        updated: Some(true),
                        cli_after: Some(v.cli.clone()),
                        ref_cli: v.cli,
                        ref_contract: v.contract,
                        delegate_refresh: true,
                        remediation: None,
                    }
                }
                Some(v) => UpdateOutcome {
                    attempted: true,
                    updated: Some(false),
                    cli_after: Some(v.cli),
                    ref_cli: env!("CARGO_PKG_VERSION").to_string(),
                    ref_contract: plugin::CONTRACT.to_string(),
                    delegate_refresh: false,
                    remediation: None,
                },
                None => UpdateOutcome {
                    attempted: true,
                    updated: None,
                    cli_after: None,
                    ref_cli: String::new(),
                    ref_contract: String::new(),
                    delegate_refresh: false,
                    remediation: None,
                },
            }
        }
    };

    let plugins = build_plugins_report(&outcome, &post_upgrade_exe)?;

    emit_value(
        &update::UpdateReport {
            channel: channel.as_str(),
            attempted: outcome.attempted,
            updated: outcome.updated,
            cli: env!("CARGO_PKG_VERSION"),
            cli_after: outcome.cli_after,
            remediation: outcome.remediation,
            plugins,
        },
        pretty,
    );
    Ok(())
}

/// 组装技能新鲜度小节，真终端场景下顺带问人要不要刷新。`current_exe()` 已经在
/// `run_update` 里探测过；这里剩下唯二"不纯"的输入是 stdin/stderr 的 TTY 探测——
/// 天然只属于"直接终端调用"这个场景，留在 bin 这层，不下沉进 lib。
fn build_plugins_report(
    outcome: &UpdateOutcome,
    exe: &Path,
) -> Result<update::PluginsReport, Error> {
    let targets = plugin::present_targets();
    let checked_targets: Vec<&'static str> = targets.iter().map(|t| t.as_str()).collect();

    if outcome.updated.is_none() {
        // 升级子进程成功了，但确认不了磁盘上的新版本号——没有可信的比对基准，
        // 宁可不评估，也不要拿一个可能错的基准假装评估过。
        return Ok(update::PluginsReport {
            checked_targets,
            evaluated: false,
            skip_reason: Some(
                "升级后无法确认磁盘上的新版本号（--version 自检失败），跳过技能新鲜度核对；\
                 重跑 `skz update` 或手动跑 `skz plugin status <target>` 确认"
                    .to_string(),
            ),
            stale: vec![],
            refresh_offered: false,
            refresh_accepted: None,
            refreshed: None,
        });
    }

    let marked = update::installed_plugins(&targets)?;
    let stale = update::find_stale(&marked, &outcome.ref_cli, &outcome.ref_contract);

    let mut refresh_offered = false;
    let mut refresh_accepted = None;
    let mut refreshed = None;

    if !stale.is_empty() && std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        refresh_offered = true;
        if prompt_refresh(&stale) {
            refresh_accepted = Some(true);
            let mut stale_targets: Vec<plugin::Target> = Vec::new();
            for s in &stale {
                // target 字符串只可能来自 Target::as_str()，五选一必中；expect 是诚实的
                // 断言，不是掩盖真会失败的路径。
                let t = parse_target(s.target).expect("target 来自 Target::as_str()");
                if !stale_targets.contains(&t) {
                    stale_targets.push(t);
                }
            }
            refreshed = Some(if outcome.delegate_refresh {
                update::refresh_delegated(exe, &stale_targets)
            } else {
                update::refresh_in_process(&stale_targets)
            });
        } else {
            refresh_accepted = Some(false);
        }
    }

    Ok(update::PluginsReport {
        checked_targets,
        evaluated: true,
        skip_reason: None,
        stale,
        refresh_offered,
        refresh_accepted,
        refreshed,
    })
}

/// 真终端时问要不要刷新过期技能；读失败按"否"处理，宁可保守。
fn prompt_refresh(stale: &[update::StalePlugin]) -> bool {
    let mut err = std::io::stderr();
    let _ = write!(
        err,
        "{} 个技能副本落后于当前二进制版本，现在刷新吗？[y/N] ",
        stale.len()
    );
    let _ = err.flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

/// 识别不出安装渠道时的兜底：指回 README 的四种公开安装渠道。
fn unknown_channel_remediation() -> serde_json::Value {
    serde_json::json!({
        "howTo": "本机没能从当前 skz 路径识别出受支持的 Homebrew 或 Scoop 安装，跳过自更新。可用对应平台包管理器重新安装：",
        "commands": [
            "brew tap --custom-remote sheng-ke-zhi/tap https://github.com/sheng-ke-zhi/skz-quant-cli",
            "brew install sheng-ke-zhi/tap/skz",
            "scoop bucket add skz https://github.com/sheng-ke-zhi/skz-quant-cli",
            "scoop install skz"
        ]
    })
}

fn parse_target(s: &str) -> Result<plugin::Target, Error> {
    match s {
        "claude" => Ok(plugin::Target::Claude),
        "codex" => Ok(plugin::Target::Codex),
        "openclaw" => Ok(plugin::Target::Openclaw),
        "hermes" => Ok(plugin::Target::Hermes),
        "dsh" => Ok(plugin::Target::Dsh),
        "workbuddy" => Ok(plugin::Target::Workbuddy),
        other => Err(Error::Args(format!(
            "未知 target {other}；可选 claude | codex | openclaw | hermes | dsh | workbuddy | all"
        ))),
    }
}

/// `all` 只处理本机识别得到的 harness。dsh 除 PATH 上的 `dsh` 外，有 `~/.dsh` / `$DSH_HOME` 也算。
fn parse_targets(s: &str) -> Result<Vec<plugin::Target>, Error> {
    if s != "all" {
        return Ok(vec![parse_target(s)?]);
    }
    let found = plugin::present_targets();
    if found.is_empty() {
        return Err(Error::Args(
            "没发现 claude、codex、openclaw、hermes、dsh 或 workbuddy；请先安装对应 harness"
                .to_string(),
        ));
    }
    Ok(found)
}

fn make_client(identity: Option<&str>) -> Result<Client, Error> {
    Ok(make_session(identity)?.0)
}

fn make_session(identity: Option<&str>) -> Result<(Client, String, &'static str), Error> {
    let mut cfg = Config::new()?;
    let selected = credentials::load_identity_for(&cfg.base_url, identity)?;
    cfg.read_only |= selected.write_policy.is_read_only();
    Ok((
        Client::new(&cfg, selected.token),
        selected.name,
        selected.auth_type,
    ))
}

fn validate_page_size(page: u32, size: u32) -> Result<(), Error> {
    if page < 1 {
        return Err(Error::Args("page 必须 >= 1".to_string()));
    }
    if !(1..=200).contains(&size) {
        return Err(Error::Args("size 必须在 1..=200".to_string()));
    }
    Ok(())
}

/// page/size 校验，size 上限按端点给（factor≤200 / strategy≤1000）。
fn validate_page_size_max(page: u32, size: u32, max: u32) -> Result<(), Error> {
    if page < 1 {
        return Err(Error::Args("page 必须 >= 1".to_string()));
    }
    if !(1..=max).contains(&size) {
        return Err(Error::Args(format!("page-size 必须在 1..={max}")));
    }
    Ok(())
}

/// 位置参数（code / id / run_id / factor_name）非空本地校验。
fn require_nonempty(s: &str, name: &str) -> Result<(), Error> {
    if s.trim().is_empty() {
        Err(Error::Args(format!("{name} 不得为空")))
    } else {
        Ok(())
    }
}

/// 可选 query 参数：Some 才推入（key 为静态字面量）。
fn push_opt<'a>(q: &mut Vec<(&'a str, String)>, key: &'a str, val: &Option<String>) {
    if let Some(v) = val {
        q.push((key, v.clone()));
    }
}

/// 实盘状态枚举本地校验（先本地失败，省一次网络往返；写命令）。
fn validate_live_status(s: &str) -> Result<(), Error> {
    match s {
        "实盘" | "暂停" | "废弃" => Ok(()),
        _ => Err(Error::Args("status 仅接受 实盘|暂停|废弃".to_string())),
    }
}

/// 策略列表后端会把错 status 当成“无匹配”，本地拦下以免把参数错当成空仓库。
fn validate_strategy_list_status(status: Option<&str>) -> Result<(), Error> {
    match status {
        None | Some("实盘" | "暂停" | "废弃") => Ok(()),
        Some(_) => Err(Error::Args(
            "status 仅接受 实盘|暂停|废弃；无效值会被后端静默当成空结果".to_string(),
        )),
    }
}

/// trades 后端会静默忽略错 kind，导致调用方误以为拿到的是筛选结果。
fn validate_trade_kind(kind: Option<&str>) -> Result<(), Error> {
    match kind {
        None | Some("win" | "loss" | "all") => Ok(()),
        Some(_) => Err(Error::Args(
            "kind 仅接受 win|loss|all；无效值会被后端静默忽略".to_string(),
        )),
    }
}

/// --from/--to 的本地校验（YYYY-MM-DD）。发请求前拦住糊糊日期，
/// 免得区间在 chart 层静默解析成空输出。
fn validate_date_flags(from: Option<&str>, to: Option<&str>) -> Result<(), Error> {
    for (name, value) in [("from", from), ("to", to)] {
        if let Some(v) = value {
            skz::chart::validate_date_flag(v).map_err(|e| Error::Args(format!("--{name}：{e}")))?;
        }
    }
    Ok(())
}

/// poll 的 fcRunId 列表：非空、且不超过平台上限 100（本地校验，发网络前失败）。
fn validate_run_ids(ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Err(Error::Args("至少给一个 fcRunId".to_string()));
    }
    if ids.len() > 100 {
        return Err(Error::Args("一次最多 100 个 fcRunId".to_string()));
    }
    if ids.iter().any(|s| s.trim().is_empty()) {
        return Err(Error::Args("fcRunId 不得为空字符串".to_string()));
    }
    Ok(())
}

fn validate_task_ids(ids: &[String]) -> Result<(), Error> {
    if ids.is_empty() {
        return Err(Error::Args("至少给一个 taskId".to_string()));
    }
    if ids.len() > 100 {
        return Err(Error::Args("一次最多 100 个 taskId".to_string()));
    }
    if ids.iter().any(|s| s.trim().is_empty()) {
        return Err(Error::Args("taskId 不得为空字符串".to_string()));
    }
    Ok(())
}

/// route 触发端点不查存在性，错 code 也会受理付费任务；先用免费资产读确认。
fn preflight_route(client: &Client, route: &str) -> Result<(), Error> {
    // 只读模式早退：闸的不变量在 client 传输层，这里纯粹是免得白跑一趟预检读。
    client.ensure_writable()?;
    let routes = retry::with_retry(|| client.factor_routes())?;
    if routes.items.iter().any(|item| item.code == route) {
        Ok(())
    } else {
        Err(Error::Args(format!(
            "route 不存在: {route}；请先用 `skz factor-routes list` 获取有效 code"
        )))
    }
}

/// BYOK 探测的额度授权门：probe 消耗用户自有模型额度，必须由人显式点头。
/// 非交互（管道/脚本/agent）只认 `--allow-llm-probe`；真终端可以问一次，
/// 读失败按拒绝处理，宁可保守。拒绝时 probe 与任务创建都不会发生。
fn authorize_llm_probe(allow: bool) -> Result<(), Error> {
    if allow {
        return Ok(());
    }
    if std::io::stdin().is_terminal() && std::io::stderr().is_terminal() {
        let mut err = std::io::stderr();
        let _ = write!(
            err,
            "启动包含一次模型可用性探测（消耗自有模型额度），继续？[y/N] "
        );
        let _ = err.flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_ok()
            && matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
        {
            return Ok(());
        }
        return Err(Error::LlmProbeUnauthorized {
            message: "用户拒绝了模型可用性探测".to_string(),
        });
    }
    Err(Error::LlmProbeUnauthorized {
        message: "非交互调用缺少模型探测授权（--allow-llm-probe）".to_string(),
    })
}

/// BYOK 挖掘前对同一配置做一次可用性探测，`ok:true` 才放行触发。
/// probe 本身花用户自有模型额度，所以**不重试**、一次定生死；HTTP 层错误
/// （鉴权/429/超时分类）走既有 `Error` 分类原样透出。传输层失败时挖掘任务
/// 尚未创建、无状态可查证，保持 `retry_later` 而非 check_existing。
/// 响应里认不出 `ok` 字段按失败处理——未知状态不得视为通过。
fn preflight_llm_config(client: &Client, config_id: &str) -> Result<(), Error> {
    let body = serde_json::json!({ "configId": config_id });
    let probe = client.llm_config_probe(&body)?;
    match probe.get("ok").and_then(|v| v.as_bool()) {
        Some(true) => Ok(()),
        Some(false) => Err(Error::LlmProbeFailed {
            message: probe
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("探测返回 ok:false")
                .to_string(),
            code: probe
                .get("code")
                .and_then(|c| c.as_str())
                .map(str::to_string),
        }),
        None => Err(Error::Internal(
            "probe 响应缺少可判定的 ok 字段；任务未创建".to_string(),
        )),
    }
}

fn normalize_refresh_codes(codes: Vec<String>) -> Result<Vec<String>, Error> {
    let mut seen = HashSet::new();
    let mut normalized = Vec::new();
    for code in codes {
        require_nonempty(&code, "code")?;
        let code = code.trim().to_string();
        if seen.insert(code.clone()) {
            normalized.push(code);
        }
    }
    if normalized.is_empty() || normalized.len() > 500 {
        return Err(Error::Args(
            "strategy refresh 需要 1–500 个去重后的策略 code".to_string(),
        ));
    }
    Ok(normalized)
}

fn preflight_strategy_refresh(client: &Client, codes: &[String]) -> Result<(), Error> {
    client.ensure_writable()?;
    let mut page = 1i64;
    let mut received = 0i64;
    let mut statuses = HashMap::new();
    loop {
        let query = [
            ("page", page.to_string()),
            ("page_size", "1000".to_string()),
        ];
        let list = retry::with_retry(|| client.strategy_list(&query))?;
        let count = list.items.len() as i64;
        for item in list.items {
            statuses.insert(item.code, item.status);
        }
        received += count;
        if count == 0 || received >= list.total {
            break;
        }
        page += 1;
    }

    let invalid = codes
        .iter()
        .filter_map(|code| match statuses.get(code) {
            Some(status) if status == "实盘" || status == "暂停" => None,
            Some(status) => Some(format!("{code}({status})")),
            None => Some(format!("{code}(不存在)")),
        })
        .collect::<Vec<_>>();
    if invalid.is_empty() {
        Ok(())
    } else {
        Err(Error::Args(format!(
            "只有实盘或暂停策略可以更新；无效目标: {}",
            invalid.join(", ")
        )))
    }
}

/// portfolio 写端点只查候选非空且会复用既有 code；把会浪费算力的情况挡在 POST 前。
fn preflight_portfolio_create(
    client: &Client,
    portfolio_code: &str,
    candidate_strategies: &[String],
) -> Result<(), Error> {
    // 同 preflight_route：早退只为省下这里最多 1+N 次翻页读，不是闸本身。
    client.ensure_writable()?;
    let portfolios = retry::with_retry(|| client.portfolio_list())?;
    if portfolios
        .items
        .iter()
        .any(|item| item.code == portfolio_code)
    {
        return Err(Error::Args(format!(
            "portfolio_code 已存在: {portfolio_code}；请使用新 code，避免重新触发并覆盖既有组合"
        )));
    }

    let mut live_codes = Vec::new();
    let mut page = 1u32;
    loop {
        let query = vec![
            ("status", "实盘".to_string()),
            ("page", page.to_string()),
            ("page_size", "1000".to_string()),
        ];
        let live = retry::with_retry(|| client.strategy_list(&query))?;
        let received = live.items.len();
        let total = live.total.max(0) as usize;
        live_codes.extend(live.items.into_iter().map(|item| item.code));
        if received == 0 || live_codes.len() >= total {
            break;
        }
        page += 1;
    }
    let invalid: Vec<&str> = candidate_strategies
        .iter()
        .filter(|code| !live_codes.iter().any(|live| live == *code))
        .map(String::as_str)
        .collect();
    if invalid.is_empty() {
        Ok(())
    } else {
        Err(Error::Args(format!(
            "candidate_strategies 中存在无效或非实盘策略: {}；请先用 `skz strategy list --status 实盘` 核对",
            serde_json::to_string(&invalid).expect("字符串数组序列化不会失败")
        )))
    }
}

/// group 的合法值随 run 变化，直接取 overview.problem_groups[].prefix 动态校验。
fn preflight_mining_group(client: &Client, run_id: &str, group: &str) -> Result<(), Error> {
    require_nonempty(group, "group")?;
    let overview = retry::with_retry(|| client.mining_overview(run_id))?;
    if overview
        .problem_groups
        .iter()
        .any(|item| item.prefix == group)
    {
        return Ok(());
    }
    let valid: Vec<&str> = overview
        .problem_groups
        .iter()
        .map(|item| item.prefix.as_str())
        .collect();
    Err(Error::Args(format!(
        "group 对当前 run 无效: {group}；可选值: {}",
        serde_json::to_string(&valid).expect("字符串数组序列化不会失败")
    )))
}

/// 保留原 JSON 请求；TOML 导入只转换格式，不筛字段、不展开调仓规则。
fn read_portfolio_config() -> Result<serde_json::Value, Error> {
    use std::io::Read as _;
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .map_err(|e| Error::Internal(format!("读取 stdin 失败: {e}")))?;
    if input.trim().is_empty() {
        return Err(Error::Args(
            "stdin 为空：需传入组合 JSON 或 portfolio.toml".into(),
        ));
    }
    let value = match serde_json::from_str::<serde_json::Value>(&input) {
        Ok(value) => value,
        Err(json_error) => {
            let config: toml::Value = toml::from_str(&input).map_err(|toml_error| {
                Error::Args(format!(
                    "stdin 不是合法组合 JSON 或 TOML：JSON: {json_error}；TOML: {toml_error}"
                ))
            })?;
            portfolio_toml_json(config)?
        }
    };
    if !value.is_object() {
        return Err(Error::Args("组合配置必须是对象".into()));
    }
    Ok(value)
}

fn portfolio_toml_json(value: toml::Value) -> Result<serde_json::Value, Error> {
    use serde_json::Value;
    Ok(match value {
        // TOML 的原生日期通过通用 Serde 转换会变成私有标记对象；接口需要 ISO 字符串。
        toml::Value::Datetime(date) => Value::String(date.to_string()),
        toml::Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(portfolio_toml_json)
                .collect::<Result<_, _>>()?,
        ),
        toml::Value::Table(table) => Value::Object(
            table
                .into_iter()
                .map(|(key, value)| Ok((key, portfolio_toml_json(value)?)))
                .collect::<Result<_, Error>>()?,
        ),
        toml::Value::Float(value) if !value.is_finite() => {
            return Err(Error::Args("组合 TOML 不允许 nan 或 inf".into()));
        }
        value => serde_json::to_value(value)
            .map_err(|e| Error::Args(format!("组合 TOML 转换失败: {e}")))?,
    })
}

/// 从 stdin 读一份 JSON body（创建类写命令的复杂输入）。
/// 只本地校验“是合法 JSON object”——非法/空/非对象在发网络前失败（exit 2）；
/// 各命令需要提前拦截的静默失败由调用方继续校验，其余字段交后端（400 → fix_params）。
fn read_stdin_json() -> Result<serde_json::Value, Error> {
    use std::io::Read as _;
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| Error::Internal(format!("读取 stdin 失败: {e}")))?;
    if buf.trim().is_empty() {
        return Err(Error::Args(
            "stdin 为空：此命令需从 stdin 传入一份 JSON body".to_string(),
        ));
    }
    let value: serde_json::Value =
        serde_json::from_str(&buf).map_err(|e| Error::Args(format!("stdin 不是合法 JSON: {e}")))?;
    if !value.is_object() {
        return Err(Error::Args("stdin JSON 必须是一个对象 {…}".to_string()));
    }
    Ok(value)
}

/// 单个策略 TOML 的字节上限，跟后端 `MAX_TOML_BYTES` 对齐。**这个是字节不是字符**
/// （后端判的是 `toml.len()`），跟 memo 的字符上限不是一回事，别互相抄。
const STRATEGY_TOML_MAX_BYTES: usize = 1024 * 1024;
/// 单批策略数与解码后 TOML 总字节上限，跟后端批量导入边界对齐。
const STRATEGY_BATCH_MAX_ITEMS: usize = 100;
const STRATEGY_BATCH_MAX_TOML_BYTES: usize = 10 * 1024 * 1024;

/// 后端 `parse_strategy_toml_with_meta` 要求的顶层键，缺一个就 42201。
/// 本地先拦，省掉一次注定失败的往返；同时给出比后端更具体的「缺哪个」。
const STRATEGY_TOML_REQUIRED: &[&str] = &[
    "strategy",
    "problem",
    "runtime",
    "model_config",
    "post_process",
    "route",
    "factors",
];

/// TOML 表示不了 null，而 `strategy definition` 的输出里就有（实测 `problem.suffix`）。
/// 递归剥掉空值——不剥的话 `toml::to_string` 直接报 "unsupported unit type"。
/// 「键不存在」和「键为 null」对后端是同一件事（它只读它认识的那几个键），所以这个
/// 丢弃是安全的；但它是一次静默转换，help 与技能文档里都写明了。
fn strip_nulls(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(m) => serde_json::Value::Object(
            m.iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k.clone(), strip_nulls(x)))
                .collect(),
        ),
        serde_json::Value::Array(a) => {
            serde_json::Value::Array(a.iter().map(strip_nulls).collect())
        }
        other => other.clone(),
    }
}

/// 解析一份策略定义，**JSON 与 TOML 双模**，统一产出 TOML 文本。
///
/// 嗅探而不是加 `--format` 开关：agent 的正常路径是 `strategy definition | jq | register`
/// （JSON），人的正常路径是 `register x.toml`，两边都不该被迫记住一个格式参数。
/// 先试 JSON——TOML 的裸键语法几乎不可能被 `serde_json` 误判成合法 JSON，反向则不然
/// （`{...}` 在 TOML 里不是合法顶层文档），所以这个顺序不会误判。
fn parse_strategy_toml(buf: String, source: &str) -> Result<String, Error> {
    if buf.trim().is_empty() {
        return Err(Error::Args(format!(
            "{source} 为空：需要一份 JSON 或 TOML 策略定义"
        )));
    }

    let text = match serde_json::from_str::<serde_json::Value>(&buf) {
        Ok(v) => {
            let obj = v.as_object().ok_or_else(|| {
                Error::Args(format!(
                    "{source} JSON 必须是一个对象 {{…}}（strategy definition 的输出形态）"
                ))
            })?;
            check_required_keys(|k| obj.contains_key(k))?;
            toml::to_string(&strip_nulls(&v))
                .map_err(|e| Error::Args(format!("{source} JSON 转 TOML 失败: {e}")))?
        }
        Err(_) => {
            let parsed: toml::Value = toml::from_str(&buf).map_err(|e| {
                Error::Args(format!("{source} 既不是合法 JSON 也不是合法 TOML: {e}"))
            })?;
            let table = parsed
                .as_table()
                .ok_or_else(|| Error::Args(format!("{source} 的策略 TOML 顶层必须是一张表")))?;
            check_required_keys(|k| table.contains_key(k))?;
            buf
        }
    };

    // 长度按**转换后**的字节数判：后端收到的是这份 TOML，不是原始 JSON。
    if text.len() > STRATEGY_TOML_MAX_BYTES {
        return Err(Error::Args(format!(
            "策略 TOML 不能超过 1 MiB（转换后 {} 字节）",
            text.len()
        )));
    }
    Ok(text)
}

/// 有文件参数时批量读取；无参数时保留管道友好的单份 stdin 输入。
fn read_strategy_tomls(files: &[PathBuf]) -> Result<Vec<String>, Error> {
    if files.len() > STRATEGY_BATCH_MAX_ITEMS {
        return Err(Error::Args(format!(
            "strategy register 每批最多读取 {STRATEGY_BATCH_MAX_ITEMS} 个文件，当前 {} 个",
            files.len()
        )));
    }

    let mut inputs = Vec::with_capacity(files.len().max(1));
    if files.is_empty() {
        use std::io::Read as _;
        let mut buf = String::new();
        std::io::stdin()
            .read_to_string(&mut buf)
            .map_err(|e| Error::Internal(format!("读取 stdin 失败: {e}")))?;
        inputs.push(("stdin".to_string(), buf));
    } else {
        for path in files {
            let buf = std::fs::read_to_string(path)
                .map_err(|e| Error::Args(format!("读取策略文件 {} 失败: {e}", path.display())))?;
            inputs.push((format!("策略文件 {}", path.display()), buf));
        }
    }

    let mut total_bytes = 0usize;
    let mut tomls = Vec::with_capacity(inputs.len());
    for (source, input) in inputs {
        let toml = parse_strategy_toml(input, &source)?;
        total_bytes += toml.len();
        if total_bytes > STRATEGY_BATCH_MAX_TOML_BYTES {
            return Err(Error::Args(format!(
                "每批策略 TOML 总大小不能超过 10 MiB（转换后 {total_bytes} 字节）"
            )));
        }
        tomls.push(toml);
    }
    Ok(tomls)
}

fn check_required_keys(has: impl Fn(&str) -> bool) -> Result<(), Error> {
    let missing: Vec<&str> = STRATEGY_TOML_REQUIRED
        .iter()
        .copied()
        .filter(|k| !has(k))
        .collect();
    if !missing.is_empty() {
        return Err(Error::Args(format!(
            "策略定义缺少必需字段: {}（完整字段见 `skz strategy definition <已有策略>` 的输出）",
            missing.join(", ")
        )));
    }
    Ok(())
}

/// memo 长度上限，跟后端 `MAX_MEMO_CHARS` 对齐。**按 Unicode 字符计，不是字节**——
/// 一段中文笔记的字节数是字符数的 3 倍，用 `len()` 会在远未超限时误拦。
const MEMO_MAX_CHARS: usize = 10_000;

/// trim 后做长度校验。后端也是先 trim 再数长度，这里照抄同一顺序——否则「首尾一堆空白
/// 正好顶到上限」这种边界上两边判定会不一致：本地拦下了，后端其实收得下。
/// `empty_hint` 是空输入时的提示语，两个调用点的补救动作不同（一个指向 `--clear`，
/// 一个指向"别传这个 flag"），所以由调用方给。
fn normalize_memo(raw: &str, empty_hint: &str) -> Result<String, Error> {
    let memo = raw.trim();
    if memo.is_empty() {
        return Err(Error::Args(empty_hint.to_string()));
    }
    let chars = memo.chars().count();
    if chars > MEMO_MAX_CHARS {
        return Err(Error::Args(format!(
            "memo 最多 {MEMO_MAX_CHARS} 个字符（按 Unicode 字符计，非字节），当前 {chars} 个"
        )));
    }
    Ok(memo.to_string())
}

/// 从 stdin 读一段纯文本笔记（不是 JSON，笔记本身可能就带引号和换行）。
/// **空输入报错而不是当成"清除"**：memo 是覆盖写，一个手滑的空管道（上游命令没输出、
/// 或 `< /dev/null`）会静默抹掉已有笔记且不可恢复；要清除就显式 `--clear`。
fn read_stdin_memo() -> Result<String, Error> {
    use std::io::Read as _;
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| Error::Internal(format!("读取 stdin 失败: {e}")))?;
    normalize_memo(
        &buf,
        "stdin 为空：memo 内容需从 stdin 传入；要清除已有笔记请显式加 --clear",
    )
}

/// 校验 `promote start --memo` 的取值。空白值直接报错而不是发一个空 memo 上去——
/// 后端会当没传处理，agent 却以为写成功了，静默无操作比报错难查得多。
fn validate_memo_arg(raw: String) -> Result<String, Error> {
    normalize_memo(&raw, "--memo 不能是空白；不需要写笔记就别传这个参数")
}

/// 提取组合预检需要的两个字段，同时把后端只会晚报的结构错误提前成 fix_params。
fn portfolio_create_identity(body: &serde_json::Value) -> Result<(String, Vec<String>), Error> {
    let portfolio_code = body
        .get("portfolio_code")
        .and_then(serde_json::Value::as_str)
        .filter(|value| !value.trim().is_empty() && *value == value.trim())
        .ok_or_else(|| Error::Args("portfolio_code 必须是非空且无首尾空格的字符串".to_string()))?;
    let candidates = body
        .get("candidate_strategies")
        .and_then(serde_json::Value::as_array)
        .filter(|items| !items.is_empty())
        .ok_or_else(|| Error::Args("candidate_strategies 必须是非空字符串数组".to_string()))?;
    let candidates = candidates
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|code| !code.trim().is_empty() && *code == code.trim())
                .map(str::to_string)
                .ok_or_else(|| {
                    Error::Args(
                        "candidate_strategies 必须是非空且无首尾空格的字符串数组".to_string(),
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((portfolio_code.to_string(), candidates))
}

/// 股票、ETF、期货 problem 的后端会接受裸代码却无法给出明确反馈；
/// 在发请求前要求这些数据集使用市场标准 symbol。
fn validate_problem_symbols(body: &serde_json::Value) -> Result<(), Error> {
    let validate_suffix = body
        .get("dataset")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|dataset| matches!(dataset, "stock" | "etf" | "future"));
    if !validate_suffix {
        return Ok(());
    }

    let Some(symbols) = body.get("symbols") else {
        return Ok(());
    };
    let symbols = symbols
        .as_array()
        .ok_or_else(|| Error::Args("symbols 必须是字符串数组".to_string()))?;

    let mut invalid = Vec::new();
    for symbol in symbols {
        let Some(symbol) = symbol.as_str() else {
            return Err(Error::Args("symbols 必须是字符串数组".to_string()));
        };
        let trimmed = symbol.trim();
        let qualified = symbol == trimmed
            && trimmed
                .rsplit_once('.')
                .is_some_and(|(code, suffix)| !code.is_empty() && !suffix.is_empty());
        if !qualified {
            invalid.push(symbol);
        }
    }

    if invalid.is_empty() {
        Ok(())
    } else {
        Err(Error::Args(format!(
            "symbols 必须包含市场后缀（如 000001.SZ）；无效值: {}。可先用 `skz symbols --keyword <代码>` 查询标准 symbol",
            serde_json::to_string(&invalid).expect("字符串数组序列化不会失败")
        )))
    }
}

/// yyyy-MM-dd 校验（含真实日历日；ISO 字典序=时间序，比较交给调用方）。
fn validate_date(s: &str) -> Result<(), Error> {
    let b = s.as_bytes();
    let shape = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit);
    if !shape {
        return Err(Error::Args(format!("日期必须为 yyyy-MM-dd: {s}")));
    }
    let y: i32 = s[0..4].parse().unwrap();
    let m: u32 = s[5..7].parse().unwrap();
    let d: u32 = s[8..10].parse().unwrap();
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        _ => 0,
    };
    if m == 0 || d == 0 || d > dim {
        return Err(Error::Args(format!("非法日期: {s}")));
    }
    Ok(())
}

/// 多 target 的技能报告：**单 target 仍出原来的对象**（形状不变、老脚本不破），
/// 只有 target `all` 命中多家时才出数组。仍是单次 stdout 写。
fn emit_multi<T: serde::Serialize>(reports: &[T], pretty: bool) {
    match reports {
        [one] => emit_value(one, pretty),
        many => emit_value(&many, pretty),
    }
}

/// 成功输出：单次写、结尾换行、flush；进程内无第二处写 stdout。
fn emit_value<T: serde::Serialize>(data: &T, pretty: bool) {
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    if pretty {
        let _ = serde_json::to_writer_pretty(&mut lock, data);
    } else {
        let _ = serde_json::to_writer(&mut lock, data);
    }
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

fn emit_error(err: &Error, identity: Option<&str>) {
    let mut body = err.to_body();
    // 写后查证必须沿用本次身份，不能意外落回机器默认账户。
    if let Some(identity) = identity
        && let Error::WriteNetwork { verify_with, .. } = err
        && let Some(remediation) = body.remediation.as_mut()
    {
        let command = verify_with.replacen("skz ", &format!("skz --id {identity} "), 1);
        if let Some(how_to) = remediation["howTo"].as_str() {
            remediation["howTo"] = how_to.replace(verify_with, &command).into();
        }
        remediation["verifyWith"] = command.into();
    }
    let stderr = std::io::stderr();
    let mut lock = stderr.lock();
    let _ = serde_json::to_writer(&mut lock, &ErrorEnvelope { error: &body });
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

/// panic → JSON internal 错误 + exit 6（release 用 panic=abort，故不走 catch_unwind）。
/// 只带位置、不带 payload，避免万一泄露。
fn install_panic_hook() {
    std::panic::set_hook(Box::new(|info| {
        let loc = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".to_string());
        emit_error(&Error::Internal(format!("panic at {loc}")), None);
        std::process::exit(6);
    }));
}
