use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    env, fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub protocol: String,
    pub command: String,
    pub args: Vec<String>,
    pub login_hint: String,
    pub custom: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}
#[derive(Clone, Serialize)]
pub struct Launch {
    pub id: String,
    pub protocol: String,
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http: Option<HttpLaunch>,
}
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpLaunch {
    base_url: String,
    model: String,
    api_key: Option<String>,
    headers: Environment,
}

fn http_protocol(protocol: &str) -> bool {
    matches!(protocol, "openai-http" | "anthropic-http")
}

// Keep both URL parsers on the same narrow subset. Credentials belong in
// encrypted fields, never in an authority, query string or fragment.
fn validate_url(url: &str) -> Result<()> {
    ensure!(
        url.len() <= 2048
            && url
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b":/._~-[]".contains(&b)),
        "Base URL 含非法字符"
    );
    let uri = url.parse::<axum::http::Uri>().context("Base URL 无效")?;
    let host = uri.host().context("请填写完整 Base URL")?;
    let authority = uri.authority().context("缺少主机名")?.as_str();
    ensure!(
        !host.is_empty()
            && (authority == host
                || uri
                    .port_u16()
                    .is_some_and(|n| n > 0 && authority == format!("{host}:{n}"))),
        "Base URL 端口无效"
    );
    if host.starts_with('[') {
        ensure!(
            host.trim_matches(['[', ']'])
                .parse::<std::net::Ipv6Addr>()
                .is_ok(),
            "IPv6 地址无效"
        );
    } else {
        ensure!(
            host.len() <= 253
                && host.split('.').all(|part| !part.is_empty()
                    && part.len() <= 63
                    && !part.starts_with('-')
                    && !part.ends_with('-')
                    && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')),
            "主机名无效"
        );
    }
    ensure!(
        url.starts_with("https://")
            || (url.starts_with("http://") && matches!(host, "127.0.0.1" | "localhost")),
        "仅支持 HTTPS 或本机 http://127.0.0.1、http://localhost"
    );
    ensure!(
        !uri.path().split('/').any(|p| matches!(p, "." | "..")),
        "Base URL 路径无效"
    );
    Ok(())
}
const API_KEY: &str = "@key";
fn update_http_secrets(values: &mut Environment, v: &Value) -> Result<()> {
    let valid =
        |s: &str| !s.is_empty() && s.len() <= 8192 && s.bytes().all(|b| (32..=126).contains(&b));
    if let Some(key) = v.get("apiKey") {
        if key.is_null() || key == "" {
            values.remove(API_KEY);
        } else {
            let key = key.as_str().context("API Key 无效")?;
            ensure!(valid(key) && !key.contains(' '), "API Key 含非法字符");
            values.insert(API_KEY.into(), key.into());
        }
    }
    if let Some(headers) = v.get("headers") {
        for (name, value) in headers.as_object().context("自定义请求头格式错误")? {
            let name = name.to_ascii_lowercase();
            ensure!(
                name.len() <= 100
                    && name.parse::<axum::http::HeaderName>().is_ok()
                    && !matches!(
                        name.as_str(),
                        "host"
                            | "authorization"
                            | "x-api-key"
                            | "anthropic-version"
                            | "content-length"
                            | "transfer-encoding"
                            | "connection"
                            | "content-type"
                            | "cookie"
                            | "accept"
                            | "expect"
                            | "upgrade"
                            | "te"
                            | "trailer"
                    )
                    && !name.starts_with("proxy-"),
                "禁止覆盖认证、连接或协议请求头"
            );
            if value.is_null() {
                values.remove(&name);
            } else {
                let value = value.as_str().context("请求头值无效")?;
                ensure!(valid(value), "请求头值需为可打印 ASCII 文本");
                values.insert(name, value.into());
            }
        }
    }
    ensure!(values.len() <= 17, "自定义请求头过多");
    Ok(())
}
struct Search {
    dirs: Vec<PathBuf>,
    adapters: PathBuf,
    managed: PathBuf,
}
impl Search {
    fn local() -> Self {
        let dirs = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .collect();
        let adapters = env::var_os("PAPERPAIR_ADAPTERS")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../Agentero/src-tauri/adapters/node_modules")
            });
        let managed = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join("Agentero/agents/antigravity-acp/agy_acp_server.exe");
        Self {
            dirs,
            adapters,
            managed,
        }
    }
    fn which(&self, command: &str) -> Option<PathBuf> {
        let name = Path::new(command);
        if name.is_absolute() {
            return name.is_file().then(|| name.to_owned());
        }
        if name.components().count() != 1 {
            return None;
        }
        for dir in &self.dirs {
            let p = dir.join(name);
            if p.is_file() && (!cfg!(windows) || p.extension().is_some()) {
                return Some(p);
            }
            if cfg!(windows) && p.extension().is_none() {
                for ext in ["exe", "com", "cmd", "bat"] {
                    let file = p.with_extension(ext);
                    if file.is_file() {
                        return Some(file);
                    }
                }
            }
        }
        None
    }
    fn argv(&self, p: &Profile) -> Option<Vec<String>> {
        if http_protocol(&p.protocol) {
            return Some(Vec::new());
        }
        let mut path = self.which(&p.command);
        if !p.custom && p.id == "antigravity-acp" && self.managed.is_file() {
            path = Some(self.managed.clone());
        }
        if !p.custom && p.id == "codex" {
            if let Some(override_path) = env::var_os("PAPERPAIR_CODEX") {
                path = Some(PathBuf::from(override_path)).filter(|v| v.is_file());
            }
            if let Some(bin) = &path {
                if bin
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("cmd"))
                {
                    let platform = if cfg!(target_arch = "aarch64") {
                        "aarch64-pc-windows-msvc"
                    } else {
                        "x86_64-pc-windows-msvc"
                    };
                    let packages = bin
                        .parent()?
                        .join("node_modules/@openai/codex/node_modules/@openai");
                    path = fs::read_dir(packages)
                        .ok()
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.path().join("vendor").join(platform).join("bin/codex.exe"))
                        .find(|p| p.is_file())
                        .or(path);
                }
            }
        }
        let mut argv = if let Some(path) = path {
            vec![path.to_string_lossy().into_owned()]
        } else if !p.custom && matches!(p.id.as_str(), "codex-acp" | "claude-agent-acp") {
            let script = self
                .adapters
                .join("@agentclientprotocol")
                .join(&p.id)
                .join("dist/index.js");
            if !script.is_file() {
                return None;
            }
            vec![
                self.which("node")?.to_string_lossy().into_owned(),
                script.to_string_lossy().into_owned(),
            ]
        } else {
            return None;
        };
        argv.extend(p.args.clone());
        Some(argv)
    }
}
fn presets() -> &'static [Profile] {
    static PRESETS: std::sync::OnceLock<Vec<Profile>> = std::sync::OnceLock::new();
    PRESETS.get_or_init(|| {
        serde_json::from_str(include_str!("../../agents/presets.json"))
            .expect("valid bundled Agent presets")
    })
}

pub struct Registry {
    dir: PathBuf,
    search: Search,
    probes: Mutex<HashMap<String, (String, Value)>>,
}
impl Registry {
    pub fn local() -> Result<Self> {
        let dir = if let Some(path) = env::var_os("PAPERPAIR_CONFIG_DIR") {
            PathBuf::from(path)
        } else {
            PathBuf::from(
                env::var_os("LOCALAPPDATA")
                    .or_else(|| env::var_os("XDG_CONFIG_HOME"))
                    .or_else(|| {
                        env::var_os("HOME")
                            .map(|h| PathBuf::from(h).join(".config").into_os_string())
                    })
                    .context("无法定位用户配置目录")?,
            )
            .join("PaperPair")
        };
        ensure!(dir.is_absolute(), "本机配置目录必须是绝对路径");
        Ok(Self {
            dir,
            search: Search::local(),
            probes: Default::default(),
        })
    }
    pub fn separate(&self, project: &Path) -> Result<()> {
        fn resolved(p: &Path) -> Result<PathBuf> {
            if p.exists() {
                return Ok(p.canonicalize()?);
            }
            let parent = p.parent().context("配置路径无效")?;
            Ok(resolved(parent)?.join(p.file_name().context("配置路径无效")?))
        }
        let root = project.canonicalize()?;
        let config = resolved(&self.dir)?;
        ensure!(
            !config.starts_with(&root) && !root.starts_with(config),
            "本机配置目录与论文目录必须分开"
        );
        Ok(())
    }
    fn database(&self, create: bool) -> Result<Option<Connection>> {
        let path = self.dir.join("agents.sqlite");
        if !create && !path.exists() {
            return Ok(None);
        }
        fs::create_dir_all(&self.dir)?;
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(4))?;
        db.execute_batch("CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY, profile TEXT NOT NULL, secrets BLOB NOT NULL, env_keys TEXT NOT NULL, version TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS templates(id TEXT PRIMARY KEY,name TEXT UNIQUE,instruction TEXT,action TEXT);
            CREATE TABLE IF NOT EXISTS defaults(role TEXT PRIMARY KEY,agent TEXT NOT NULL);")?;
        Ok(Some(db))
    }
    fn rows(&self) -> Result<Vec<(Profile, Vec<String>, String)>> {
        let mut rows: Vec<_> = presets()
            .iter()
            .cloned()
            .map(|p| (p, Vec::new(), String::new()))
            .collect();
        if let Some(db) = self.database(false)? {
            let mut q = db.prepare("SELECT profile,env_keys,version FROM agents ORDER BY rowid")?;
            let mut r = q.query([])?;
            while let Some(row) = r.next()? {
                rows.push((
                    serde_json::from_str(&row.get::<_, String>(0)?)?,
                    serde_json::from_str(&row.get::<_, String>(1)?)?,
                    row.get(2)?,
                ));
            }
        }
        Ok(rows)
    }
    fn identified(&self, id: &str) -> Result<(Profile, Vec<String>, String)> {
        self.rows()?
            .into_iter()
            .find(|(p, _, _)| p.id == id)
            .context("Agent 已删除或未注册")
    }
    fn preferred(&self, role: &str) -> Result<Option<String>> {
        let Some(db) = self.database(false)? else {
            return Ok(None);
        };
        Ok(db
            .query_row("SELECT agent FROM defaults WHERE role=?", [role], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn default_for(&self, role: &str, demo: bool) -> Result<String> {
        if let Some(id) = self.preferred(role)? {
            return Ok(id);
        }
        if demo {
            return Ok("recording".into());
        }
        Ok(self
            .rows()?
            .into_iter()
            .find(|(p, _, _)| self.search.argv(p).is_some())
            .map_or(String::new(), |(p, _, _)| p.id))
    }
    pub fn auto_translator(&self, demo: bool, last: Option<String>) -> Result<String> {
        if let Some(id) = self.preferred("translate")? {
            return Ok(id);
        }
        if let Some(id) = last {
            if (demo && id == "recording")
                || self
                    .identified(&id)
                    .ok()
                    .is_some_and(|(p, _, _)| self.search.argv(&p).is_some())
            {
                return Ok(id);
            }
        }
        self.default_for("translate", demo)
    }
    pub fn list(&self, demo: bool) -> Result<Value> {
        let mut out = Vec::new();
        for (p, keys, v) in self.rows()? {
            let argv = self.search.argv(&p);
            let installed = argv.is_some();
            let fingerprint = format!("{}:{:?}", v, argv);
            let cached = self
                .probes
                .lock()
                .unwrap()
                .get(&p.id)
                .filter(|(f, _)| *f == fingerprint)
                .map(|(_, s)| s.clone());
            let mut row = serde_json::to_value(&p)?;
            row["installed"] = json!(installed);
            if http_protocol(&p.protocol) {
                row["hasApiKey"] = json!(keys.iter().any(|k| k == API_KEY));
                row["headerNames"] =
                    json!(keys.iter().filter(|k| *k != API_KEY).collect::<Vec<_>>());
            } else {
                row["envKeys"] = json!(keys);
            }
            row["version"] = json!(v);
            row["resolved"] = json!(argv.as_ref().and_then(|a| a.first()));
            row["probe"] = cached
                .unwrap_or_else(|| json!({"status":if installed{"untested"}else{"not_installed"}}));
            out.push(row);
        }
        if demo {
            out.push(json!({"id":"recording","name":"方案示例 · 固定回放","protocol":"cli","custom":false,"installed":true,"demo":true,"probe":{"status":"demo"}}));
        }
        Ok(
            json!({"agents":out,"review":self.default_for("review",demo)?,"translate":self.default_for("translate",demo)?}),
        )
    }
    pub fn launch(&self, id: &str, demo: bool) -> Result<(Launch, String)> {
        if id == "recording" && demo {
            return Ok((
                Launch {
                    id: id.into(),
                    protocol: "cli".into(),
                    argv: vec![],
                    env: Default::default(),
                    http: None,
                },
                String::new(),
            ));
        }
        let (p, _, version) = self.identified(id)?;
        let argv = self
            .search
            .argv(&p)
            .context("not_installed：未找到 Agent 可执行文件")?;
        let fp = format!("{}:{:?}", version, Some(&argv));
        let mut env = if p.custom {
            let db = self.database(false)?.context("Agent 配置缺失")?;
            let raw: Vec<u8> = db.query_row(
                "SELECT secrets FROM agents WHERE id=? AND version=?",
                params![id, version],
                |r| r.get(0),
            )?;
            unseal(&raw)?
        } else {
            BTreeMap::new()
        };
        let http = if http_protocol(&p.protocol) {
            validate_url(&p.base_url)?;
            Some(HttpLaunch {
                base_url: p.base_url,
                model: p.model,
                api_key: env.remove(API_KEY),
                headers: std::mem::take(&mut env),
            })
        } else {
            None
        };
        Ok((
            Launch {
                http,
                id: id.into(),
                protocol: p.protocol,
                argv,
                env,
            },
            fp,
        ))
    }
    pub fn login_hint(&self, id: &str) -> Result<String> {
        Ok(self.identified(id)?.0.login_hint)
    }
    pub fn remember(&self, id: &str, version: String, result: &Value) {
        self.probes
            .lock()
            .unwrap()
            .insert(id.into(), (version, result.clone()));
    }
    pub fn set_default(&self, v: &Value) -> Result<()> {
        let role = crate::strval(v, "role")?;
        ensure!(matches!(role, "review" | "translate"), "默认用途无效");
        let id = crate::strval(v, "id")?;
        let mut db = self.database(true)?.unwrap();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        ensure!(
            presets().iter().any(|p| p.id == id)
                || tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM agents WHERE id=?)",
                    [id],
                    |r| r.get::<_, bool>(0)
                )?,
            "请选择已注册的 Agent"
        );
        tx.execute(
            "INSERT OR REPLACE INTO defaults VALUES(?,?)",
            params![role, id],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn save(&self, v: &Value) -> Result<String> {
        let name = crate::strval(v, "name")?.trim();
        let protocol = crate::strval(v, "protocol")?;
        let is_http = http_protocol(protocol);
        ensure!(
            !name.is_empty() && name.len() <= 160 && !name.chars().any(char::is_control),
            "Agent 名称无效"
        );
        let (command, args, login_hint, base_url, model) = if is_http {
            let url = crate::strval(v, "baseUrl")?;
            validate_url(url)?;
            let model = crate::strval(v, "model")?;
            ensure!(
                !model.trim().is_empty()
                    && model.len() <= 256
                    && !model.chars().any(char::is_control),
                "模型名称无效"
            );
            ("", vec![], "", url.trim_end_matches('/'), model.trim())
        } else {
            ensure!(matches!(protocol, "acp" | "cli"), "Agent 协议无效");
            let command = crate::strval(v, "command")?.trim();
            let args: Vec<String> = serde_json::from_value(v["args"].clone())?;
            let login_hint = v["loginHint"].as_str().unwrap_or_default().trim();
            ensure!(
                !command.is_empty()
                    && command.len() <= 2048
                    && !command.contains('\0')
                    && args.len() <= 128
                    && login_hint.len() <= 512
                    && args.iter().all(|s| s.len() < 16384 && !s.contains('\0')),
                "Agent 命令或参数无效"
            );
            ensure!(
                Path::new(command).is_absolute() || Path::new(command).components().count() == 1,
                "命令请使用绝对路径或 PATH 中的程序名"
            );
            (command, args, login_hint, "", "")
        };
        let mut db = self.database(true)?.unwrap();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let id = v["id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("custom-{}", crate::uid()));
        let mut values = if v["id"].is_string() {
            let (raw, old): (Vec<u8>, String) = tx
                .query_row(
                    "SELECT secrets,profile FROM agents WHERE id=? AND version=?",
                    params![id, crate::strval(v, "version")?],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .context("冲突：自定义 Agent 已修改或删除")?;
            let old: Profile = serde_json::from_str(&old)?;
            ensure!(
                http_protocol(&old.protocol) == is_http,
                "请新建不同类型的引擎"
            );
            if is_http && (old.base_url != base_url || old.protocol != protocol) && !raw.is_empty()
            {
                ensure!(
                    v.get("apiKey").is_some(),
                    "目标地址或协议已变更，请重新填写或明确清除凭据"
                );
                BTreeMap::new()
            } else {
                unseal(&raw)?
            }
        } else {
            BTreeMap::new()
        };
        if is_http {
            update_http_secrets(&mut values, v)?;
        } else if let Some(updates) = v["env"].as_object() {
            for (k, val) in updates {
                ensure!(
                    !k.is_empty()
                        && k.len() < 128
                        && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                        && !k.to_uppercase().starts_with("PAPERPAIR_"),
                    "环境变量名称无效"
                );
                if val.is_null() {
                    values.remove(k);
                } else {
                    let s = val.as_str().context("环境变量值无效")?;
                    ensure!(s.len() < 32768 && !s.contains('\0'), "环境变量值无效");
                    values.insert(k.clone(), s.to_owned());
                }
            }
        }
        ensure!(values.len() <= 64, "环境变量过多");
        let p = Profile {
            id: id.clone(),
            name: name.into(),
            protocol: protocol.into(),
            command: command.into(),
            args,
            login_hint: login_hint.into(),
            custom: true,
            base_url: base_url.into(),
            model: model.into(),
        };
        tx.execute(
            "INSERT OR REPLACE INTO agents VALUES(?,?,?,?,?)",
            params![
                id,
                serde_json::to_string(&p)?,
                seal(&values)?,
                serde_json::to_string(&values.keys().collect::<Vec<_>>())?,
                crate::uid()
            ],
        )?;
        tx.commit()?;
        Ok(id)
    }
    pub fn templates(&self) -> Result<Vec<Value>> {
        let Some(db) = self.database(false)? else {
            return Ok(vec![]);
        };
        let mut q =
            db.prepare("SELECT id,name,instruction,action FROM templates ORDER BY rowid")?;
        let rows=q.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?,"instruction":r.get::<_,String>(2)?,"action":r.get::<_,String>(3)?})))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub fn template(&self, op: &str, v: &Value) -> Result<Value> {
        let db = self.database(true)?.unwrap();
        if op == "template.delete" {
            ensure!(
                db.execute(
                    "DELETE FROM templates WHERE id=?",
                    [crate::strval(v, "id")?]
                )? == 1,
                "模板已删除"
            );
            return Ok(json!({}));
        }
        let name = crate::strval(v, "name")?.trim();
        let text = crate::strval(v, "instruction")?.trim();
        let action = crate::strval(v, "action")?;
        ensure!(
            !name.is_empty()
                && !name.chars().any(char::is_control)
                && name.chars().count() <= 24
                && !text.is_empty()
                && text.len() < 16000
                && matches!(action, "rewrite" | "explain"),
            "模板名称、指令或类型无效"
        );
        let id = crate::uid();
        ensure!(db.execute("INSERT OR IGNORE INTO templates SELECT ?,?,?,? WHERE (SELECT count(*) FROM templates)<48",
            params![id,name,text,action])?==1,"模板同名或已满 48 条");
        Ok(json!({"id":id}))
    }
    pub fn remove(&self, v: &Value) -> Result<()> {
        let id = crate::strval(v, "id")?;
        let mut db = self.database(true)?.unwrap();
        let tx = db.transaction()?;
        ensure!(
            tx.execute(
                "DELETE FROM agents WHERE id=? AND version=?",
                params![id, crate::strval(v, "version")?]
            )? == 1,
            "冲突：自定义 Agent 已修改或删除"
        );
        tx.execute("DELETE FROM defaults WHERE agent=?", [id])?;
        tx.commit()?;
        self.probes.lock().unwrap().remove(id);
        Ok(())
    }
}

type Environment = BTreeMap<String, String>;
fn seal(values: &Environment) -> Result<Vec<u8>> {
    if values.is_empty() {
        return Ok(vec![]);
    }
    protect(&serde_json::to_vec(values)?, true)
}
fn unseal(raw: &[u8]) -> Result<Environment> {
    if raw.is_empty() {
        return Ok(BTreeMap::new());
    }
    Ok(serde_json::from_slice(&protect(raw, false)?)?)
}
#[cfg(windows)]
fn protect(input: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into()?,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // DPAPI allocates the output with LocalAlloc; it belongs to this call.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(
                &src,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        ensure!(ok != 0, "当前 Windows 账户无法加解密 Agent 环境变量");
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(data)
    }
}
#[cfg(not(windows))]
fn protect(_: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("当前平台尚未配置系统凭据存储")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn registry(base: &Path) -> Registry {
        let bin = base.join("bin");
        fs::create_dir_all(&bin).unwrap();
        Registry {
            dir: base.join("settings"),
            search: Search {
                dirs: vec![bin],
                adapters: base.join("adapters"),
                managed: base.join("managed/agy_acp_server.exe"),
            },
            probes: Default::default(),
        }
    }
    #[test]
    fn detects_path_staged_adapter_and_missing_command_without_execution() {
        let temp = tempfile::tempdir().unwrap();
        let r = registry(temp.path());
        let bin = &r.search.dirs[0];
        let suffix = if cfg!(windows) { ".exe" } else { "" };
        for name in ["node", "opencode"] {
            fs::write(bin.join(format!("{name}{suffix}")), b"fixture").unwrap();
        }
        if cfg!(windows) {
            fs::write(bin.join("opencode"), b"#!/bin/sh").unwrap();
            assert_eq!(
                r.search.which("opencode").unwrap(),
                bin.join("opencode.exe")
            );
        }
        let js = r
            .search
            .adapters
            .join("@agentclientprotocol/claude-agent-acp/dist/index.js");
        fs::create_dir_all(js.parent().unwrap()).unwrap();
        fs::write(&js, b"fixture").unwrap();
        let (a, _) = r.launch("claude-agent-acp", false).unwrap();
        assert_eq!(Path::new(&a.argv[1]), js);
        assert_eq!(r.launch("opencode", false).unwrap().0.argv[1], "acp");
        assert!(r.launch("kimi", false).is_err());
        fs::write(bin.join(format!("claude-agent-acp{suffix}")), b"fixture").unwrap();
        assert_eq!(r.launch("claude-agent-acp", false).unwrap().0.argv.len(), 1);
        assert!(r.launch("recording", false).is_err());
        assert!(!r.dir.exists());
    }
    #[cfg(windows)]
    #[test]
    fn custom_configuration_secrets_defaults_and_clean_zip() {
        use std::io::Cursor;
        let temp = tempfile::tempdir().unwrap();
        let r = registry(temp.path());
        let paper = temp.path().join("paper");
        fs::create_dir(&paper).unwrap();
        fs::write(
            paper.join("main.tex"),
            br"\documentclass{article}\begin{document}Hi.\end{document}",
        )
        .unwrap();
        r.separate(&paper).unwrap();
        assert!(r.separate(temp.path()).is_err());
        let exe = std::env::current_exe().unwrap();
        let secret = "synthetic-secret-for-dpapi-test";
        let mut profile = json!({"name":"My Agent","protocol":"acp","command":exe,"args":["arg with spaces"],"env":{"API_KEY":secret}});
        let id = r.save(&profile).unwrap();
        let version = r.identified(&id).unwrap().2;
        r.set_default(&json!({"role":"review","id":id})).unwrap();
        r.set_default(&json!({"role":"translate","id":"agy"}))
            .unwrap();
        let reopened = registry(temp.path());
        assert_eq!(reopened.default_for("review", false).unwrap(), id);
        assert_eq!(reopened.default_for("translate", false).unwrap(), "agy");
        assert_eq!(
            reopened.launch(&id, false).unwrap().0.env["API_KEY"],
            secret
        );
        let api = reopened.list(false).unwrap().to_string();
        assert!(api.contains("API_KEY") && !api.contains(secret));
        let bytes = fs::read(r.dir.join("agents.sqlite")).unwrap();
        assert!(!bytes.windows(secret.len()).any(|s| s == secret.as_bytes()));
        profile["id"] = json!(id);
        profile["version"] = json!(version);
        profile["env"] = json!({});
        profile["name"] = json!("Renamed");
        r.save(&profile).unwrap();
        assert!(r.save(&profile).is_err());
        assert_eq!(r.launch(&id, false).unwrap().0.env["API_KEY"], secret);
        profile["version"] = json!(r.identified(&id).unwrap().2);
        profile["env"] = json!({"API_KEY":null});
        r.save(&profile).unwrap();
        assert!(r.launch(&id, false).unwrap().0.env.is_empty());
        profile["version"] = json!(r.identified(&id).unwrap().2);
        r.remove(&profile).unwrap();
        assert!(r.identified(&id).is_err());
        assert_eq!(r.preferred("review").unwrap(), None);
        let zip = zip::ZipArchive::new(Cursor::new(
            crate::archive::pack(&paper.canonicalize().unwrap()).unwrap(),
        ))
        .unwrap();
        assert_eq!(zip.file_names().collect::<Vec<_>>(), vec!["main.tex"]);
    }

    #[test]
    fn templates_persist_separately_and_validate_names() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let r = registry(tmp.path());
        let v = json!({"name":"实验","instruction":"保留所有数字","action":"rewrite"});
        let saved = r.template("template.save", &v)?;
        assert!(r.template("template.save", &v).is_err());
        assert!(r
            .template(
                "template.save",
                &json!({"name":" ","instruction":"a","action":"rewrite"})
            )
            .is_err());
        let fresh = registry(tmp.path());
        let items = fresh.templates()?;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["instruction"], v["instruction"]);
        fresh.template("template.delete", &saved)?;
        assert!(r.templates()?.is_empty());
        Ok(())
    }

    #[test]
    fn http_addresses_and_reserved_headers_are_checked() {
        for url in [
            "https://api.example.org/v1",
            "http://127.0.0.1:11434/v1",
            "http://localhost:9000",
            "https://[::1]:8443/api/v1",
        ] {
            validate_url(url).unwrap();
        }
        for url in [
            "http://localhost.example",
            "http://127.0.0.2",
            "ftp://localhost",
            "http://localhost@evil.net",
            "http://localhost:0",
            "http://localhost:99999",
            "https://host/?token=123",
            "https://host/#secret",
            "https://host\n/f",
            "https://foo\\@bar",
            "https:///v1",
            "http://localhost/../foo",
            "file:///tmp/file",
            "http://127.0.0.1%00",
        ] {
            assert!(validate_url(url).is_err(), "{url}");
        }
        for v in [
            json!({"headers":{"Host":"x"}}),
            json!({"headers":{"x-demo":"x\r\nInjected: foo"}}),
            json!({"headers":{"Authorization":"a"}}),
            json!({"apiKey":"abc\nxyz"}),
        ] {
            assert!(update_http_secrets(&mut Environment::new(), &v).is_err());
        }
    }

    #[cfg(windows)]
    #[test]
    fn http_dpapi_round_trip_and_destination_change() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let r = registry(tmp.path());
        let mut v = json!({"name":"Engine","protocol":"openai-http","baseUrl":"http://localhost:9000/v1","model":"my-model","apiKey":"safe-test-key","headers":{"X-Token":"extra-test-header"}});
        let id = r.save(&v)?;
        let fresh = registry(tmp.path());
        let (launch, _) = fresh.launch(&id, false)?;
        assert!(launch.env.is_empty() && launch.argv.is_empty());
        let http = launch.http.unwrap();
        assert_eq!(http.api_key.as_deref(), Some("safe-test-key"));
        assert_eq!(http.headers["x-token"], "extra-test-header");
        let public = fresh.list(false)?.to_string();
        let raw = fs::read(r.dir.join("agents.sqlite"))?;
        for secret in ["extra-test-header", "safe-test-key"] {
            assert!(!public.contains(secret));
            assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
        v["id"] = json!(id);
        v["version"] = json!(r.identified(&id)?.2);
        v.as_object_mut().unwrap().remove("apiKey");
        v.as_object_mut().unwrap().remove("headers");
        v["baseUrl"] = json!("https://elsewhere.example/v1");
        assert!(r.save(&v).is_err());
        v["apiKey"] = Value::Null;
        v["protocol"] = json!("anthropic-http");
        r.save(&v)?;
        let changed = r.launch(&id, false)?.0.http.unwrap();
        assert!(changed.api_key.is_none() && changed.headers.is_empty());
        let paper = tmp.path().join("paper");
        fs::create_dir(&paper)?;
        fs::write(paper.join("main.tex"), r"\documentclass{article}")?;
        r.separate(&paper)?;
        let archive = zip::ZipArchive::new(std::io::Cursor::new(crate::archive::pack(&paper)?))?;
        assert_eq!(archive.file_names().collect::<Vec<_>>(), ["main.tex"]);
        Ok(())
    }
}
