//! 命名身份凭据仓库 + auth 管理。
//!
//! 路径仍为 Unix `~/.config/skz/credentials`、Windows LocalAppData 下的同名文件。
//! 旧版纯文本 token 会在内存中映射为 active 的 `default` 身份；只有下一次 auth 写
//! 操作才把文件原子迁移为版本化 JSON。token 始终只来自该受限权限文件。

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::token::Token;

const STORE_VERSION: u8 = 1;
const LEGACY_IDENTITY: &str = "default";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WritePolicy {
    Deny,
    Allow,
}

impl WritePolicy {
    pub fn is_read_only(self) -> bool {
        self == Self::Deny
    }
}

#[derive(Serialize, Deserialize)]
struct StoredIdentity {
    account: String,
    token: String,
    #[serde(rename = "writePolicy")]
    write_policy: WritePolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    oauth: Option<OAuthCredential>,
}

/// 不派生 Debug，防止 refresh token 被错误输出。
#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthCredential {
    pub refresh_token: String,
    pub expires_at: u64,
    pub token_endpoint: String,
    pub base_url: String,
    #[serde(default)]
    pub refresh_pending: bool,
}

#[derive(Serialize, Deserialize)]
struct CredentialStore {
    version: u8,
    active: Option<String>,
    identities: BTreeMap<String, StoredIdentity>,
}

impl CredentialStore {
    fn empty() -> Self {
        Self {
            version: STORE_VERSION,
            active: None,
            identities: BTreeMap::new(),
        }
    }

    fn selected_name<'a>(&'a self, identity: Option<&'a str>) -> Result<Option<&'a str>, Error> {
        if let Some(name) = identity {
            validate_name(name, "identity")?;
            if !self.identities.contains_key(name) {
                return Err(Error::Args(format!(
                    "身份 {name:?} 不存在；先运行 `skz auth list` 查看可用身份"
                )));
            }
            return Ok(Some(name));
        }
        if let Some(active) = &self.active
            && !self.identities.contains_key(active)
        {
            return Err(Error::Internal(format!(
                "credentials 中的 active 身份 {active:?} 不存在"
            )));
        }
        Ok(self.active.as_deref())
    }

    fn selected_credential(&self, identity: Option<&str>) -> Result<SelectedCredential, Error> {
        let name = self.selected_name(identity)?.ok_or_else(|| {
            if self.identities.is_empty() {
                Error::MissingCredentials
            } else {
                Error::IdentityRequired {
                    identities: self.identities.keys().cloned().collect(),
                }
            }
        })?;
        let identity = &self.identities[name];
        Ok(SelectedCredential {
            name: name.to_owned(),
            auth_type: if identity.oauth.is_some() {
                "oauth"
            } else {
                "api_key"
            },
            token: Token::new(identity.token.clone()),
            write_policy: identity.write_policy,
        })
    }
}

pub struct SelectedCredential {
    pub name: String,
    pub auth_type: &'static str,
    pub token: Token,
    pub write_policy: WritePolicy,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityInfo {
    pub name: String,
    pub account: String,
    pub write_policy: WritePolicy,
    pub active: bool,
    pub auth_type: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthList {
    pub active: Option<String>,
    pub identities: Vec<IdentityInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub present: bool,
    pub active: Option<String>,
    pub account: Option<String>,
    pub write_policy: Option<WritePolicy>,
    pub read_only: bool,
    pub global_read_only: bool,
    pub auth_type: Option<&'static str>,
    pub expires_in: Option<u64>,
    pub login_required: bool,
}

pub fn credentials_path() -> Result<PathBuf, Error> {
    // Windows 的 Known Folder API 会忽略 HOME 和 XDG_CONFIG_HOME。仅调试版的
    // 集成测试子进程可隔离配置根目录，凭据仍只从该目录中的文件读取。
    #[cfg(all(windows, debug_assertions))]
    if let Some(dir) = std::env::var_os("SKZ_TEST_CONFIG_ROOT") {
        let root = PathBuf::from(dir);
        if !root.is_absolute() {
            return Err(Error::Internal("测试配置路径必须为绝对路径".into()));
        }
        return Ok(root.join("skz").join("credentials"));
    }
    let base = directories::BaseDirs::new()
        .ok_or_else(|| Error::Internal("无法定位配置目录".to_string()))?;
    #[cfg(target_os = "macos")]
    let config_dir = base.home_dir().join(".config");
    #[cfg(not(target_os = "macos"))]
    let config_dir = base.config_local_dir().to_path_buf();
    Ok(config_dir.join("skz").join("credentials"))
}

/// 加载当前默认身份。存在身份但尚未选择时，返回可供 agent 分支的 `IdentityRequired`。
pub fn load_selected() -> Result<SelectedCredential, Error> {
    read_store()?.selected_credential(None)
}

/// OAuth 在业务请求之前续期；不重放任何业务请求。
pub fn load_selected_for(base_url: &str) -> Result<SelectedCredential, Error> {
    load_identity_for(base_url, None)
}

/// 显式身份仅影响本次选择；OAuth 续期仍在同一文件锁内完成，不修改默认身份。
pub fn load_identity_for(
    base_url: &str,
    identity: Option<&str>,
) -> Result<SelectedCredential, Error> {
    let _lock = lock_store()?;
    let mut store = read_store()?;
    if let Some(name) = store.selected_name(identity)?.map(str::to_owned) {
        let identity = store
            .identities
            .get_mut(&name)
            .ok_or_else(|| Error::Internal("默认身份不存在".into()))?;
        if let Some(oauth) = &identity.oauth {
            if oauth.base_url != base_url {
                return Err(crate::oauth::auth_error(
                    "OAuth 身份属于其他 API 地址，请选择匹配身份或重新登录",
                ));
            }
            if oauth.refresh_pending {
                return Err(crate::oauth::auth_error(
                    "上次 OAuth 刷新结果不确定，请运行 skz auth login <identity> --replace 重新登录并指定写策略",
                ));
            }
            if oauth.expires_at <= crate::oauth::now() + 60 {
                let endpoint = oauth.token_endpoint.clone();
                let refresh = oauth.refresh_token.clone();
                // 轮换请求可能已生效；先落盘标记，崩溃或网络失败后不能重用旧 refresh token。
                identity.oauth.as_mut().unwrap().refresh_pending = true;
                write_store(&store)?;
                let tokens = crate::oauth::refresh(&endpoint, &refresh, base_url)?;
                let identity = store.identities.get_mut(&name).unwrap();
                identity.token = tokens.access_token;
                let oauth = identity.oauth.as_mut().unwrap();
                oauth.refresh_token = tokens.refresh_token;
                oauth.expires_at = crate::oauth::now().saturating_add(tokens.expires_in);
                oauth.refresh_pending = false;
                write_store(&store)?;
            }
        }
    }
    store.selected_credential(identity)
}

pub fn check_login(name: &str, account: Option<&str>, replace: bool) -> Result<(), Error> {
    validate_name(name, "identity")?;
    validate_name(account.unwrap_or(name), "account")?;
    let _lock = lock_store()?;
    if read_store()?.identities.contains_key(name) && !replace {
        return Err(Error::Args("身份已存在；覆盖请显式加 --replace".into()));
    }
    Ok(())
}

pub(crate) fn save_oauth(
    name: &str,
    account: Option<&str>,
    write_policy: WritePolicy,
    replace: bool,
    token: String,
    oauth: OAuthCredential,
) -> Result<IdentityInfo, Error> {
    validate_name(name, "identity")?;
    validate_name(account.unwrap_or(name), "account")?;
    let _lock = lock_store()?;
    let mut store = read_store()?;
    if store.identities.contains_key(name) && !replace {
        return Err(Error::Args("身份已存在；覆盖请显式加 --replace".into()));
    }
    store.identities.insert(
        name.to_owned(),
        StoredIdentity {
            account: account.unwrap_or(name).to_owned(),
            token,
            write_policy,
            oauth: Some(oauth),
        },
    );
    write_store(&store)?;
    Ok(identity_info(&store, name).unwrap())
}

/// 独立锁文件不会随 credentials 的原子 rename 更换 inode。
fn lock_store() -> Result<fs::File, Error> {
    let path = credentials_path()?;
    let parent = path.parent().unwrap();
    fs::create_dir_all(parent).map_err(|_| Error::Internal("创建配置目录失败".into()))?;
    restrict_dir(parent);
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path.with_extension("lock"))
        .map_err(|_| Error::Internal("打开凭据锁失败".into()))?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| Error::Internal("获取凭据锁失败".into()))?;
    Ok(file)
}

/// 旧版入口：覆盖 `default` 身份，并立即把它设为默认，保持单 key 用户行为不变。
pub fn set_from_stdin() -> Result<IdentityInfo, Error> {
    let token = read_token_from_stdin()?;
    let _lock = lock_store()?;
    let mut store = read_store()?;
    store.identities.insert(
        LEGACY_IDENTITY.to_string(),
        StoredIdentity {
            account: LEGACY_IDENTITY.to_string(),
            token,
            write_policy: WritePolicy::Allow,
            oauth: None,
        },
    );
    store.active = Some(LEGACY_IDENTITY.to_string());
    write_store(&store)?;
    Ok(identity_info(&store, LEGACY_IDENTITY).expect("刚插入的 default 身份必须存在"))
}

pub fn add_from_stdin(
    name: &str,
    account: Option<&str>,
    write_policy: WritePolicy,
    replace: bool,
) -> Result<IdentityInfo, Error> {
    check_login(name, account, replace)?;
    let token = read_token_from_stdin()?;
    let _lock = lock_store()?;
    validate_name(name, "identity")?;
    let account = account.unwrap_or(name);
    validate_name(account, "account")?;
    let mut store = read_store()?;
    if store.identities.contains_key(name) && !replace {
        return Err(Error::Args(format!(
            "身份 {name:?} 已存在；确认要覆盖时显式加 --replace"
        )));
    }
    store.identities.insert(
        name.to_string(),
        StoredIdentity {
            account: account.to_string(),
            token,
            write_policy,
            oauth: None,
        },
    );
    write_store(&store)?;
    Ok(identity_info(&store, name).expect("刚插入的身份必须存在"))
}

pub fn list() -> Result<AuthList, Error> {
    let store = read_store()?;
    let identities = store
        .identities
        .keys()
        .filter_map(|name| identity_info(&store, name))
        .collect();
    Ok(AuthList {
        active: store.active,
        identities,
    })
}

pub fn use_identity(name: &str) -> Result<IdentityInfo, Error> {
    let _lock = lock_store()?;
    validate_name(name, "identity")?;
    let mut store = read_store()?;
    if !store.identities.contains_key(name) {
        return Err(Error::Args(format!(
            "身份 {name:?} 不存在；先运行 `skz auth list` 查看可用身份"
        )));
    }
    store.active = Some(name.to_string());
    write_store(&store)?;
    Ok(identity_info(&store, name).expect("已校验的身份必须存在"))
}

pub fn remove(name: &str) -> Result<serde_json::Value, Error> {
    let _lock = lock_store()?;
    validate_name(name, "identity")?;
    let mut store = read_store()?;
    if store.identities.remove(name).is_none() {
        return Err(Error::Args(format!("身份 {name:?} 不存在")));
    }
    if store.active.as_deref() == Some(name) {
        store.active = None;
    }
    write_store(&store)?;
    Ok(serde_json::json!({
        "removed": name,
        "active": store.active,
    }))
}

pub fn status(global_read_only: bool) -> Result<AuthStatus, Error> {
    status_for(None, global_read_only)
}

/// 检查本次选中的身份；不续期，也不改变默认身份。
pub fn status_for(identity: Option<&str>, global_read_only: bool) -> Result<AuthStatus, Error> {
    let store = read_store()?;
    let name = store.selected_name(identity)?;
    let selected = name.and_then(|name| store.identities.get(name));
    Ok(AuthStatus {
        present: selected.is_some(),
        active: name.map(str::to_owned),
        account: selected.map(|item| item.account.clone()),
        write_policy: selected.map(|item| item.write_policy),
        read_only: global_read_only
            || selected.is_some_and(|item| item.write_policy.is_read_only()),
        global_read_only,
        auth_type: selected.map(|identity| {
            if identity.oauth.is_some() {
                "oauth"
            } else {
                "api_key"
            }
        }),
        expires_in: selected.and_then(|identity| {
            identity
                .oauth
                .as_ref()
                .map(|oauth| oauth.expires_at.saturating_sub(crate::oauth::now()))
        }),
        login_required: selected
            .and_then(|identity| identity.oauth.as_ref())
            .is_some_and(|oauth| oauth.refresh_pending),
    })
}

/// 旧版入口：只删除 `default`，不影响后来添加的命名身份。
pub fn unset() -> Result<serde_json::Value, Error> {
    let _lock = lock_store()?;
    let mut store = read_store()?;
    let removed = store.identities.remove(LEGACY_IDENTITY).is_some();
    if store.active.as_deref() == Some(LEGACY_IDENTITY) {
        store.active = None;
    }
    if removed || credentials_path()?.exists() {
        write_store(&store)?;
    }
    Ok(serde_json::json!({
        "removed": if removed { Some(LEGACY_IDENTITY) } else { None::<&str> },
        "active": store.active,
    }))
}

fn identity_info(store: &CredentialStore, name: &str) -> Option<IdentityInfo> {
    let identity = store.identities.get(name)?;
    Some(IdentityInfo {
        name: name.to_string(),
        account: identity.account.clone(),
        write_policy: identity.write_policy,
        active: store.active.as_deref() == Some(name),
        auth_type: if identity.oauth.is_some() {
            "oauth"
        } else {
            "api_key"
        },
    })
}

fn validate_name(value: &str, field: &str) -> Result<(), Error> {
    let valid = !value.is_empty()
        && value.len() <= 64
        && value.bytes().enumerate().all(|(index, byte)| match byte {
            b'a'..=b'z' => true,
            b'0'..=b'9' => index > 0,
            b'.' | b'_' | b'-' => index > 0,
            _ => false,
        });
    if !valid {
        return Err(Error::Args(format!(
            "{field} 只接受小写字母开头、其后为小写字母/数字/._- 的 1～64 字符名称"
        )));
    }
    Ok(())
}

fn read_token_from_stdin() -> Result<String, Error> {
    let mut buf = String::new();
    std::io::stdin()
        .read_to_string(&mut buf)
        .map_err(|e| Error::Internal(format!("读取 stdin 失败: {e}")))?;
    let token = buf.trim();
    if token.is_empty() {
        return Err(Error::Args("stdin 为空，未提供 token".to_string()));
    }
    Ok(token.to_string())
}

fn read_store() -> Result<CredentialStore, Error> {
    let path = credentials_path()?;
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(CredentialStore::empty()),
        Err(e) => return Err(Error::Internal(format!("读取 credentials 失败: {e}"))),
    };
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return Ok(CredentialStore::empty());
    }
    if !trimmed.starts_with('{') {
        let mut identities = BTreeMap::new();
        identities.insert(
            LEGACY_IDENTITY.to_string(),
            StoredIdentity {
                account: LEGACY_IDENTITY.to_string(),
                token: trimmed.to_string(),
                write_policy: WritePolicy::Allow,
                oauth: None,
            },
        );
        return Ok(CredentialStore {
            version: STORE_VERSION,
            active: Some(LEGACY_IDENTITY.to_string()),
            identities,
        });
    }
    let store: CredentialStore = serde_json::from_str(trimmed)
        .map_err(|e| Error::Internal(format!("credentials JSON 无法解析: {e}")))?;
    if store.version != STORE_VERSION {
        return Err(Error::Internal(format!(
            "不支持的 credentials 版本 {}",
            store.version
        )));
    }
    for (name, identity) in &store.identities {
        validate_name(name, "identity")
            .map_err(|e| Error::Internal(format!("credentials identity 非法: {e}")))?;
        validate_name(&identity.account, "account")
            .map_err(|e| Error::Internal(format!("credentials account 非法: {e}")))?;
        if identity.token.trim().is_empty() {
            return Err(Error::Internal(format!(
                "credentials 身份 {name:?} 的 token 为空"
            )));
        }
    }
    Ok(store)
}

fn write_store(store: &CredentialStore) -> Result<(), Error> {
    let path = credentials_path()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| Error::Internal(format!("创建配置目录失败: {e}")))?;
        restrict_dir(parent);
    }
    let content = serde_json::to_string(store)
        .map_err(|e| Error::Internal(format!("序列化 credentials 失败: {e}")))?;
    write_restricted(&path, &content)
}

#[cfg(unix)]
fn write_restricted(path: &Path, content: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let tmp = path.with_extension("tmp");
    let mut f = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| Error::Internal(format!("写入 credentials 失败: {e}")))?;
    f.set_permissions(fs::Permissions::from_mode(0o600))
        .map_err(|e| Error::Internal(format!("限制 credentials 权限失败: {e}")))?;
    f.write_all(content.as_bytes())
        .map_err(|e| Error::Internal(format!("写入 credentials 失败: {e}")))?;
    f.sync_all()
        .map_err(|e| Error::Internal(format!("同步 credentials 失败: {e}")))?;
    fs::rename(&tmp, path).map_err(|e| Error::Internal(format!("提交 credentials 失败: {e}")))?;
    Ok(())
}

#[cfg(not(unix))]
fn write_restricted(path: &Path, content: &str) -> Result<(), Error> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, content).map_err(|e| Error::Internal(format!("写入 credentials 失败: {e}")))?;
    fs::rename(&tmp, path).map_err(|e| Error::Internal(format!("提交 credentials 失败: {e}")))?;
    Ok(())
}

#[cfg(unix)]
fn restrict_dir(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrict_dir(_dir: &Path) {}
