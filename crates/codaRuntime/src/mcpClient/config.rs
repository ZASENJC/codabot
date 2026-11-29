//! MCP 服务配置：与 `mcpServerSchema` 同样的字段、上限和拒绝条件，以及 `settings.json` 快照。
use super::McpError;
use crate::tools::trimJs;
use coda_core::storage::ScopedFiles;
use reqwest::header::{HeaderName, HeaderValue};
use serde_json::{Map, Value, json};
use std::path::Path;
use url::Url;
use uuid::Uuid;

/// 与旧实现一致：长度按 JS 字符串（UTF-16 单元）计。
const textLimit: usize = 8192;
const settingsLimit: usize = 16 * 1024 * 1024;

pub(super) type Pairs = Vec<(String, String)>;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Endpoint {
    Stdio {
        command: String,
        args: Option<Vec<String>>,
        env: Option<Pairs>,
        cwd: Option<String>,
    },
    Http {
        url: String,
        headers: Option<Pairs>,
    },
    /// 旧版 HTTP+SSE。地址原样保留，不改写成 Streamable HTTP。
    Sse {
        url: String,
        headers: Option<Pairs>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Server {
    pub id: Option<String>,
    pub name: String,
    pub enabled: bool,
    pub codaEnabled: bool,
    pub(super) endpoint: Endpoint,
}

impl Server {
    pub fn id(&self) -> &str {
        self.id.as_deref().unwrap_or_default()
    }

    /// 连接修订：除 `codaEnabled` 外任一字段变化都要重连。
    pub fn sameConnection(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.enabled == other.enabled
            && self.endpoint == other.endpoint
    }

    pub fn secrets(&self) -> impl Iterator<Item = &str> {
        let pairs = match &self.endpoint {
            Endpoint::Stdio { env, .. } => env,
            Endpoint::Http { headers, .. } | Endpoint::Sse { headers, .. } => headers,
        };
        pairs.iter().flatten().map(|(_, value)| value.as_str())
    }

    pub fn toValue(&self) -> Value {
        let record = |pairs: &Pairs| {
            Value::Object(
                pairs
                    .iter()
                    .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
                    .collect(),
            )
        };
        let mut value = json!({
            "name": self.name,
            "enabled": self.enabled,
            "codaEnabled": self.codaEnabled,
        });
        if let Some(id) = &self.id {
            value["id"] = json!(id);
        }
        match &self.endpoint {
            Endpoint::Stdio {
                command,
                args,
                env,
                cwd,
            } => {
                value["transport"] = json!("stdio");
                value["command"] = json!(command);
                if let Some(args) = args {
                    value["args"] = json!(args);
                }
                if let Some(env) = env {
                    value["env"] = record(env);
                }
                if let Some(cwd) = cwd {
                    value["cwd"] = json!(cwd);
                }
            }
            Endpoint::Http { url, headers } | Endpoint::Sse { url, headers } => {
                value["transport"] = json!(if matches!(self.endpoint, Endpoint::Sse { .. }) {
                    "sse"
                } else {
                    "http"
                });
                value["url"] = json!(url);
                if let Some(headers) = headers {
                    value["headers"] = record(headers);
                }
            }
        }
        value
    }

    /// 对应旧 `validateServer` 在 schema 之外的两项平台约束。
    pub fn checkPlatform(&self) -> Result<(), McpError> {
        let Endpoint::Stdio { cwd, .. } = &self.endpoint else {
            return Ok(());
        };
        if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
            return Err(McpError::invalid(
                "当前移动端不支持启动本地 MCP，请添加远程 MCP",
            ));
        }
        // `has_root` 与 Node 的 isAbsolute 一致：Windows 上 `\dir` 也算绝对路径。
        if cwd
            .as_deref()
            .is_some_and(|dir| !dir.is_empty() && !Path::new(dir).has_root())
        {
            return Err(McpError::invalid("MCP 工作目录必须是绝对路径"));
        }
        Ok(())
    }
}

pub(super) fn length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// 旧 `textSchema`：字符串、至多 8192、不含空字符。
pub(super) fn text(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|text| length(text) <= textLimit && !text.contains('\0'))
}

pub(super) fn texts(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()
        .filter(|items| items.len() <= 256)?
        .iter()
        .map(|item| text(item).map(str::to_owned))
        .collect()
}

pub(super) fn record(value: &Value) -> Option<Pairs> {
    value
        .as_object()?
        .iter()
        .map(|(key, value)| {
            ((1..=256).contains(&length(key)))
                .then(|| text(value).map(|value| (key.clone(), value.to_owned())))
                .flatten()
        })
        .collect()
}

/// `new Headers()` 的取值规则：去掉两端空白，只接受单字节字符，拒绝换行与空字符。
pub(super) fn header(name: &str, value: &str) -> Option<(HeaderName, HeaderValue)> {
    let value = value.trim_matches(['\t', ' ', '\r', '\n']);
    let bytes = value
        .chars()
        .map(|c| {
            u8::try_from(u32::from(c))
                .ok()
                .filter(|b| !matches!(b, 0 | b'\r' | b'\n'))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut value = HeaderValue::from_bytes(&bytes).ok()?;
    value.set_sensitive(true);
    Some((HeaderName::from_bytes(name.as_bytes()).ok()?, value))
}

fn address(value: &Value) -> Option<String> {
    let raw = value.as_str().filter(|text| length(text) <= textLimit)?;
    let url = Url::parse(raw).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| raw.to_owned())
}

fn optional<T>(
    map: &Map<String, Value>,
    key: &'static str,
    read: impl Fn(&Value) -> Option<T>,
) -> Result<Option<T>, &'static str> {
    map.get(key).map(|value| read(value).ok_or(key)).transpose()
}

/// 校验一份配置。失败时返回出错字段名；多余字段与结构错误返回「配置」。
pub(crate) fn parse(value: &Value) -> Result<Server, &'static str> {
    let map = value.as_object().ok_or("配置")?;
    let transport = map
        .get("transport")
        .and_then(Value::as_str)
        .ok_or("transport")?;
    let own: &[&str] = match transport {
        "stdio" => &["command", "args", "env", "cwd"],
        "http" | "sse" => &["url", "headers"],
        _ => return Err("transport"),
    };
    let common = ["id", "name", "enabled", "codaEnabled", "transport"];
    if map
        .keys()
        .any(|key| !common.contains(&key.as_str()) && !own.contains(&key.as_str()))
    {
        return Err("配置");
    }
    let id = optional(map, "id", |value| {
        value
            .as_str()
            .filter(|id| id.len() == 36 && Uuid::parse_str(id).is_ok())
            .map(str::to_owned)
    })?;
    let name = map
        .get("name")
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|name| (1..=100).contains(&length(name)))
        .ok_or("name")?
        .to_owned();
    let enabled = map
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or("enabled")?;
    let codaEnabled = optional(map, "codaEnabled", Value::as_bool)?.unwrap_or(true);
    let endpoint = if transport == "stdio" {
        let command = map
            .get("command")
            .and_then(text)
            .filter(|command| !trimJs(command).is_empty())
            .ok_or("command")?
            .to_owned();
        Endpoint::Stdio {
            command,
            args: optional(map, "args", texts)?,
            env: optional(map, "env", |value| {
                record(value)
                    .filter(|pairs| !pairs.iter().any(|(key, _)| key.contains(['=', '\0'])))
            })?,
            cwd: optional(map, "cwd", |value| text(value).map(str::to_owned))?,
        }
    } else {
        let url = map.get("url").and_then(address).ok_or("url")?;
        let headers = optional(map, "headers", |value| {
            record(value).filter(|pairs| {
                pairs
                    .iter()
                    .all(|(name, value)| header(name, value).is_some())
            })
        })?;
        if transport == "sse" {
            Endpoint::Sse { url, headers }
        } else {
            Endpoint::Http { url, headers }
        }
    };
    Ok(Server {
        id,
        name,
        enabled,
        codaEnabled,
        endpoint,
    })
}

/// 已保存的服务。无法通过校验的条目保留名称与编号，让工具列表能指出故障。
#[derive(Clone, Debug)]
pub(super) struct Saved {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub codaEnabled: bool,
    pub server: Result<Server, String>,
}

fn saved(value: &Value) -> Option<Saved> {
    let id = value.get("id")?.as_str()?.to_owned();
    let server = parse(value)
        .map_err(|field| format!("MCP 配置的 {field} 格式无效，请在设置中重新保存"))
        .and_then(|server| {
            server.checkPlatform().map_err(|error| error.message)?;
            Ok(server)
        });
    Some(Saved {
        id,
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("MCP")
            .to_owned(),
        enabled: value.get("enabled") == Some(&Value::Bool(true)),
        codaEnabled: value.get("codaEnabled") != Some(&Value::Bool(false)),
        server,
    })
}

/// 读取数据目录中的当前快照；文件不存在等于没有服务。
pub(super) fn snapshot(data: &Path) -> Result<Vec<Saved>, McpError> {
    let unavailable = || McpError::new(503, "无法读取 MCP 配置");
    let files = ScopedFiles::openUnleased(data).map_err(|_| unavailable())?;
    let bytes = match files.read("settings.json", settingsLimit) {
        Ok(bytes) => bytes,
        Err(error) if error.code() == "ENOENT" => return Ok(Vec::new()),
        Err(_) => return Err(unavailable()),
    };
    let value: Value = serde_json::from_slice(&bytes).map_err(|_| unavailable())?;
    Ok(value
        .get("mcpServers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(saved)
        .collect())
}
