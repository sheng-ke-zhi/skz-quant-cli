## v0.1.53 (2026-12-26)

### Feat

- **youpu**: 集成有谱评测、统一登录和六平台 AI 技能
- expose portfolio position risk to agents

### Fix

- **auth**: 将测试站旧 OAuth 授权地址指向量化前端
- **portfolio**: encode Chinese aliases as a single URL path segment

## v0.1.52 (2026-11-06)

### Feat

- support per-command identity selection with --id

## v0.1.51 (2026-11-04)

### Fix

- include position risk in route audit

## v0.1.50 (2026-11-04)

### Feat

- **portfolio**: add position risk query and skill documentation

### Fix

- align route deletion with permanent factor cascade

## v0.1.49 (2026-10-28)

### Fix

- trust system CAs and raise business response limit
- **release**: display Chinese name for WorkBuddy installer

## Unreleased

- 修正路线删除契约：删除路线会永久删除全部关联因子（含已软删）、标签、评估和汇总。CLI 透出预演/实删 `deleted_factors`；旧后端缺失时为 null（未知），不能解释为保留因子或零删除。
- 更新 Agent 人工确认、force 护栏和部分失败续作规则及所有平台插件，补充离线契约与确认规则回归。

## v0.1.48 (2026-10-27)

### Fix

- **release**: restore annotated tag after Actions checkout

## v0.1.47 (2026-10-27)

### Feat

- **windows**: add one-click WorkBuddy setup and recovery

### Fix

- **windows**: restore existing plugins and allow hostless uninstall
- **pipeline**: 修复重复重试与本地拒绝后的恢复

## v0.1.46 (2026-10-23)

### Feat

- **plugin**: 新增因子路线创建技能与离线预检 (#20)

## v0.1.45 (2026-10-22)

### Feat

- **cli**: mine start BYOK 启动前强制预检模型配置并要求探测授权 (#53)

## v0.1.44 (2026-10-22)

### Fix

- **skill**: BYOK 挖掘前强制预检模型配置并修正退出码表 (#52)

## v0.1.43 (2026-10-21)

### Feat

- **portfolio**: 支持前端同款 Agent 构建及完整 TOML 导入 (#50)

### Fix

- **cli**: 对齐全部已支持命令的后端契约 (#51)

## v0.1.42 (2026-10-16)

### Feat

- **auth**: support browser OAuth login with automatic token refresh

## v0.1.41 (2026-10-15)

### Feat

- **portfolio**: support reading raw TOML config (#25)

## v0.1.40 (2026-10-13)

### Feat

- **mine**: support saved LLM configuration selection (#24)

## v0.1.39 (2026-10-11)

### Feat

- 增加组合最新持仓获取命令 (#22)

## v0.1.38 (2026-09-19)

### Feat

- **strategy**: add symbol daily returns command (#13)

### Fix

- **skill**: include workbuddy in plugin install target lists (#19)
- **skill**: include skz-openapi in the eight-skill division table (#18)
- **openapi**: rewrite offline reference links to local pages and absolute docs URLs

## v0.1.37 (2026-09-14)

### Feat

- **plugin**: add Windows WorkBuddy native plugin adapter
- **plugin**: add skz-openapi catalog and harden uncertain-write verification
- **cli**: cover all public OpenAPI routes

### Fix

- **test**: copy WorkBuddy fixture files explicitly on Windows
- **workbuddy**: normalize manifest paths before verbatim path joins

## v0.1.36 (2026-09-08)

### Feat

- **cli**: support batch factor soft deletion and synchronize plugin contracts
- **skill**: skz-openapi 落位 plugin-src 作者源并接入构建
- **skill**: 新增 skz-openapi skill——开放 API references 与 quant 站点地图

### Refactor

- **skill**: skz-openapi references 改用 user-instructions docs/api 源文件

## v0.1.35 (2026-09-06)

### Feat

- **strategy**: 新增 live-analysis 与 experiment performance-report 分腿曲线读取

## v0.1.34 (2026-09-04)

### Fix

- make strategy saves free

## v0.1.33 (2026-09-03)

### Feat

- **wallet**: 新增钱包计费检查与实盘策略批量更新能力

## v0.1.32 (2026-09-02)

### Feat

- 支持通用投研资产赠予与契约 4.2

## v0.1.31 (2026-09-01)

## v0.1.30 (2026-08-28)

### Fix

- **client**: encode strategy tag path segments
- **release**: add resumable release artifacts and npm propagation checks

## v0.1.29 (2026-08-28)

### Fix

- **npm**: resolve native package aliases

## v0.1.28 (2026-08-28)

### Feat

- **plugins**: add DeepSeek Harness (dsh) target
- **plugins**: add target overlays and generated bundle CI checks

### Fix

- require review before route and problem creation

## v0.1.27 (2026-08-23)

## v0.1.26 (2026-08-21)

### Feat

- add market data and portfolio refresh commands
- publish CLI under scoped npm package

## v0.1.25 (2026-08-20)

### Fix

- **plugin**: add manual remediation commands when native installation fails

## v0.1.24 (2026-08-20)

### Feat

- **skills**: add skz-create-problem skill for research problem definition

### Fix

- **skills**: restore 5-option freq enum and sync contract doc
- **skills**: correct freq_options to 15分钟/60分钟/日线
- **release**: make npm publication resumable

## v0.1.23 (2026-08-14)

### Feat

- replace skills installer with native plugins
- **skills**: require explicit target
- **npm**: restore native package with skill bundle

### Fix

- **release**: publish native npm packages

## v0.1.22 (2026-08-13)

### Feat

- **mining**: align run deletion API
- **skills**: migrate Codex installs to agents directory
- **skills**: add progressive workflows and validation tools

### Refactor

- **skills**: split candidate workflows from strategy

## v0.1.21 (2026-08-13)

### Refactor

- **skills**: ship external harness bundles

## v0.1.20 (2026-08-13)

### Fix

- align experiment candidate lifecycle

## v0.1.19 (2026-08-12)

### Fix

- **client**: map research 2xx business codes to retry_later

## v0.1.18 (2026-08-11)

### Fix

- align research factor contracts

## v0.1.17 (2026-08-11)

### Feat

- **auth**: 支持命名身份与读写策略管理

## v0.1.16 (2026-08-10)

### Feat

- **problem**: 支持删除研究问题

## v0.1.15 (2026-08-10)

### Feat

- **strategy**: sync latest positions contract
- **problem**: 接入研究问题物理删除接口

## v0.1.14 (2026-08-07)

### Feat

- **cli**: 分页默认每页 5 条

## v0.1.13 (2026-08-06)

### Feat

- **gift**: 接入策略赠予码五个接口
- **delete**: 接入删整次探索与删研究路线两个接口

## v0.1.12 (2026-08-06)

### Feat

- **config**: 用 SKZ_READ_ONLY 禁掉全部写与触发

## v0.1.11 (2026-08-04)

### Fix

- **problem**: 同步研究问题时间上限契约

## v0.1.10 (2026-08-03)

### Feat

- **update**: 支持 Homebrew 和 Scoop 自更新
- **strategy**: 支持多文件批量登记并移除 --realtime
- **config**: 支持通过环境变量切换服务器

### Fix

- **problem**: 按数据集条件校验 symbols 市场后缀

## v0.1.9 (2026-07-31)

### Feat

- **strategy**: 新增策略直接登记与用户笔记管理能力

## v0.1.8 (2026-07-30)

### Fix

- 前置校验静默失败的参数与付费任务引用

## v0.1.7 (2026-07-30)

### Feat

- 时间戳输出统一换算成东八区（契约 2.2 → 2.3）

### Fix

- 付费任务预检 route/problem/实盘候选与组合 code 冲突，固定枚举和挖掘筛选不再静默失败（契约 2.3 → 2.4）

## v0.1.6 (2026-07-30)

### Refactor

- 移除 workspace 命令面（工作区归主站开通，不属开放 API）

## v0.1.5 (2026-07-30)

## v0.1.4 (2026-07-28)

### Feat

- **experiment**: 支持删除未入库探索候选
- **release**: 自动同步 Homebrew 和 Scoop 包管理器分发 metadata

## v0.1.3 (2026-07-27)

### Fix

- **release**: 由本地发布脚本通过 gh 上传 GitHub Release 产物

## v0.1.2 (2026-07-27)

### Feat

- **release**: 自动发布到 PyPI 和 GitHub Release
- **update**: 新增 skz update 自更新子命令

### Fix

- **pypi**: wheel 脚本 zip 权限补 S_IFREG，修复 pip 装后无执行位

### Refactor

- **client**: 迁移 ureq 2→3.2


- edition 2024、MSRV 1.97.1，松绑 ureq 并规范技能对人话术

## v0.1.1 (2026-07-25)

### BREAKING CHANGE

- `skz skill *` → `skz skills *`,老名字 exit 2
fix_params(clap unrecognized subcommand)。上线前改,无兼容层。
- `skz skill show playbook` → `skz skill show guide`;
装出来的目录 `skz-playbook/` → `skz-guide/`,frontmatter `name` 同改。
装过旧版的机器需先 uninstall 旧目录(或手删),否则新版 install 会与
旧目录并存、旧的永不更新。

### Feat

- **portfolio**: 新增组合 CLI 与第四册 skill
- **skill**: 四家 harness adapter 全支持 + --target all
- **error**: 写的传输层错误标「结果未知」并给查证指引
- 技能套件（三册）+ skz skill 安装器 + 研究/实盘命令面
- 实现面向 agent 的胜可知开放平台 skz CLI

### Fix

- **contract**: 写超时归 check_existing(exit 7)，契约升 2.1
- **error**: 平台面 404/422 归 fix_params，别掉进 internal

### Refactor

- **cli**: 子命令 skill 改成 skills
- **skill**: 第三册 playbook 改名 guide
