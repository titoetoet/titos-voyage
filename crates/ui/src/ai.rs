//! The AI providers Titos can ask (Explain), their API keys and models: `ai.toml` in Titos'
//! folder (`/var/local/titos/ai.toml` on the Kindle), edited in Settings → Reading → Explain.
//!
//! ```toml
//! provider = "openai"          # the one used
//!
//! [anthropic]
//! api-key = "sk-ant-…"
//! model = "claude-haiku-5-5"   # optional: the provider's default
//!
//! [custom]                     # any server with OpenAI's chat completions API
//! api-url = "http://192.168.1.10:11434/v1/chat/completions"
//! model = "llama3.2"
//! ```
//!
//! The first version of the file (`api-key`, `model`, `api-url` at the top, Claude only) is
//! still read, as the Anthropic provider's. Two APIs cover them all: Anthropic's Messages and
//! OpenAI's chat completions, which Gemini, OpenRouter and local servers (Ollama, LM Studio)
//! offer too. Requests go through the system's `curl`, so TLS stays out of the apps.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const CONFIG_FILE: &str = "ai.toml";
const ANTHROPIC_VERSION: &str = "2026-10-21";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Anthropic,
    OpenAi,
}

/// A provider: its key in `ai.toml`, name, API, address and default model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub api: Api,
    pub url: &'static str,
    pub model: &'static str,
    /// Where to get a key.
    pub keys_at: &'static str,
    /// Read when the file has no key.
    pub env: &'static str,
}

pub const PROVIDERS: &[Provider] = &[
    Provider { id: "anthropic", name: "Anthropic (Claude)", api: Api::Anthropic,
               url: "https://api.anthropic.com/v1/messages", model: "claude-haiku-5-5",
               keys_at: "console.anthropic.com", env: "ANTHROPIC_API_KEY" },
    Provider { id: "openai", name: "OpenAI (ChatGPT)", api: Api::OpenAi,
               url: "https://api.openai.com/v1/chat/completions", model: "gpt-5-mini",
               keys_at: "platform.openai.com/api-keys", env: "OPENAI_API_KEY" },
    Provider { id: "gemini", name: "Google Gemini", api: Api::OpenAi,
               url: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions", model: "gemini-2.5-flash",
               keys_at: "aistudio.google.com/apikey", env: "GEMINI_API_KEY" },
    Provider { id: "openrouter", name: "OpenRouter", api: Api::OpenAi,
               url: "https://openrouter.ai/api/v1/chat/completions", model: "google/gemini-2.5-flash",
               keys_at: "openrouter.ai/keys", env: "OPENROUTER_API_KEY" },
    Provider { id: "custom", name: "Other (OpenAI-compatible)", api: Api::OpenAi,
               url: "", model: "",
               keys_at: "your server", env: "" },
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.id == id)
}

/// A provider's settings; empty fields mean its defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ProviderConf {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub api_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub provider: String,
    // The first version: Claude only.
    #[serde(skip_serializing)]
    api_key: String,
    #[serde(skip_serializing)]
    model: String,
    #[serde(skip_serializing)]
    api_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    anthropic: Option<ProviderConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    openai: Option<ProviderConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gemini: Option<ProviderConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    openrouter: Option<ProviderConf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    custom: Option<ProviderConf>,
    /// `ai.toml` was there but couldn't be read: `save` keeps a copy of it first.
    #[serde(skip)]
    unreadable: bool,
}

impl Config {
    /// Reads `ai.toml` in `dir`; a missing or broken file gives the defaults.
    pub fn load(dir: &Path) -> Config {
        let path = dir.join(CONFIG_FILE);
        let config = match fs::read_to_string(&path) {
            Ok(s) => toml::from_str::<Config>(&s).unwrap_or_else(|e| {
                eprintln!("Can't parse {}: {}.", path.display(), e);
                Config { unreadable: true, ..Config::default() }
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => {
                eprintln!("Can't read {}: {}.", path.display(), e);
                Config { unreadable: true, ..Config::default() }
            },
        };
        config.migrated()
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        toml::from_str::<Config>(text).map(Config::migrated).map_err(|e| e.to_string())
    }

    /// The first version's keys become the Anthropic provider's.
    fn migrated(mut self) -> Config {
        let legacy = ProviderConf { api_key: std::mem::take(&mut self.api_key).trim().to_string(),
                                    model: std::mem::take(&mut self.model).trim().to_string(),
                                    api_url: std::mem::take(&mut self.api_url).trim().to_string() };
        if self.anthropic.is_none() && legacy != ProviderConf::default() {
            self.anthropic = Some(legacy);
        }
        if provider(&self.provider).is_none() {
            self.provider = "anthropic".to_string();
        }
        self
    }

    /// The provider used.
    pub fn current(&self) -> &'static Provider {
        provider(&self.provider).unwrap_or(&PROVIDERS[0])
    }

    pub fn get(&self, id: &str) -> ProviderConf {
        self.slot(id).and_then(Option::as_ref).cloned().unwrap_or_default()
    }

    fn slot(&self, id: &str) -> Option<&Option<ProviderConf>> {
        Some(match id {
            "anthropic" => &self.anthropic,
            "openai" => &self.openai,
            "gemini" => &self.gemini,
            "openrouter" => &self.openrouter,
            "custom" => &self.custom,
            _ => return None,
        })
    }

    pub fn set(&mut self, id: &str, conf: ProviderConf) {
        let conf = ProviderConf { api_key: conf.api_key.trim().to_string(), model: conf.model.trim().to_string(),
                                  api_url: conf.api_url.trim().to_string() };
        let value = (conf != ProviderConf::default()).then_some(conf);
        match id {
            "anthropic" => self.anthropic = value,
            "openai" => self.openai = value,
            "gemini" => self.gemini = value,
            "openrouter" => self.openrouter = value,
            "custom" => self.custom = value,
            _ => (),
        }
    }

    /// Whether `id` has a key (in the file or the environment).
    pub fn has_key(&self, id: &str) -> bool {
        self.resolved(id).is_some_and(|r| !r.api_key.is_empty())
    }

    /// `id`'s settings with its defaults filled in.
    pub fn resolved(&self, id: &str) -> Option<Resolved> {
        let p = provider(id)?;
        let c = self.get(id);
        let mut api_key = c.api_key;
        if api_key.is_empty() && !p.env.is_empty() {
            api_key = std::env::var(p.env).unwrap_or_default().trim().to_string();
        }
        Some(Resolved {
            provider: p,
            api_key,
            model: if c.model.is_empty() { p.model.to_string() } else { c.model },
            api_url: if c.api_url.is_empty() { p.url.to_string() } else { c.api_url },
        })
    }

    pub fn to_toml(&self) -> String {
        let body = toml::to_string(self).unwrap_or_default();
        format!("# Titos' AI providers (Settings → Reading → Explain). Keep this file private: it holds API keys.\n{}", body)
    }

    /// Writes `ai.toml` in `dir`, readable by its owner only.
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        let path = dir.join(CONFIG_FILE);
        // Its keys for the other providers are in there.
        if self.unreadable && path.exists() {
            crate::titos_file::keep_aside(&path)
                .map_err(|e| format!("{} couldn't be read, nor copied aside: {}", CONFIG_FILE, e))?;
        }
        let tmp = dir.join(format!("{}.{}.tmp", CONFIG_FILE, std::process::id()));
        let result = (|| {
            let mut file = fs::File::create(&tmp)?;
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600)).ok();
            file.write_all(self.to_toml().as_bytes())?;
            file.sync_all()?;
            fs::rename(&tmp, &path)
        })();
        result.map_err(|e| {
            fs::remove_file(&tmp).ok();
            format!("Can't save {}: {}", path.display(), e)
        })
    }
}

/// A provider ready to be asked.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub provider: &'static Provider,
    pub api_key: String,
    pub model: String,
    pub api_url: String,
}

/// `sk-ant-…a3f`: enough of a key to recognize it.
pub fn mask(key: &str) -> String {
    let key = key.trim();
    let n = key.chars().count();
    if n <= 10 {
        return "•".repeat(n);
    }
    let head: String = key.chars().take(6).collect();
    let tail: String = key.chars().skip(n - 4).collect();
    format!("{}…{}", head, tail)
}

/// Asks the provider: `system` instructions, the user's `prompt`. Blocking: call it from a
/// thread. The error is a sentence for the user.
pub fn complete(r: &Resolved, system: &str, prompt: &str, max_tokens: u32) -> Result<String, String> {
    if r.api_url.is_empty() {
        return Err(format!("No address for {}: add it in Settings → Reading → Explain.", r.provider.name));
    }
    if r.api_key.is_empty() && r.provider.id != "custom" {
        return Err(format!("No API key for {} yet: add one in Settings → Reading → Explain.", r.provider.name));
    }
    let (body, headers) = match r.provider.api {
        Api::Anthropic => (json!({
            "model": r.model,
            "max_tokens": max_tokens,
            "output_config": { "effort": "low" },
            "system": system,
            "messages": [{ "role": "user", "content": prompt }],
        }), vec![format!("anthropic-version: {}", ANTHROPIC_VERSION), format!("x-api-key: {}", r.api_key)]),
        Api::OpenAi => {
            let mut body = json!({
                "model": r.model,
                "messages": [{ "role": "system", "content": system }, { "role": "user", "content": prompt }],
            });
            // OpenAI's reasoning models think at length by default; others may refuse the field.
            if r.provider.id == "openai" && (r.model.starts_with("gpt-5") || r.model.starts_with('o')) {
                body["reasoning_effort"] = json!("low");
            }
            let mut headers = Vec::new();
            if !r.api_key.is_empty() {
                headers.push(format!("authorization: Bearer {}", r.api_key));
            }
            (body, headers)
        },
    };

    // Wi-Fi may have been turned off to save the battery (`net`).
    if r.provider.id != "custom" {
        crate::net::ensure_online(crate::net::WAIT);
    }
    let mut command = Command::new("curl");
    command.args(["-sS", "--fail-with-body", "-m", "60", "--connect-timeout", "10"])
           .args(["-H", "content-type: application/json"]);
    // The key goes in a header read from stdin's neighbour: never on the command line, where
    // `ps` would show it. curl reads `-H @file`; a pipe isn't seekable, so a config on stdin.
    let mut config = String::new();
    for h in &headers {
        config += &format!("header = \"{}\"\n", h.replace('\\', "\\\\").replace('"', "\\\""));
    }
    let data = body.to_string();
    config += &format!("data-binary = \"{}\"\n", data.replace('\\', "\\\\").replace('"', "\\\""));
    command.args(["-K", "-"]).arg(&r.api_url)
           .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Can't run curl: {}", e))?;
    child.stdin.take().unwrap().write_all(config.as_bytes()).map_err(|e| e.to_string())?;
    let output = child.wait_with_output().map_err(|e| e.to_string())?;

    let response: Option<Value> = serde_json::from_slice(&output.stdout).ok();
    if !output.status.success() {
        // An API error has a JSON body with a message, a network error only curl's message.
        let message = response.as_ref().and_then(error_message).unwrap_or_else(|| {
            let m = String::from_utf8_lossy(&output.stderr).trim().to_string();
            m.strip_prefix("curl: ").unwrap_or(&m).to_string()
        });
        return Err(if message.is_empty() { format!("Can't reach {}.", r.provider.name) } else { message });
    }
    let response = response.ok_or_else(|| "The answer can't be read.".to_string())?;
    let text = match r.provider.api {
        Api::Anthropic => {
            if response.get("stop_reason").and_then(Value::as_str) == Some("refusal") {
                return Err("The AI declined to answer about this passage.".to_string());
            }
            response.get("content").and_then(Value::as_array)
                .map(|blocks| blocks.iter()
                     .filter(|b| b.get("type").and_then(Value::as_str) == Some("text"))
                     .filter_map(|b| b.get("text").and_then(Value::as_str))
                     .collect::<Vec<_>>().join("\n"))
                .unwrap_or_default()
        },
        Api::OpenAi => {
            let message = response.pointer("/choices/0/message");
            if let Some(refusal) = message.and_then(|m| m.get("refusal")).and_then(Value::as_str).filter(|r| !r.is_empty()) {
                return Err(refusal.to_string());
            }
            message.and_then(|m| m.get("content")).and_then(Value::as_str).unwrap_or_default().to_string()
        },
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(format!("{} gave no answer.", r.provider.name));
    }
    Ok(text)
}

/// The message of an API error: `{"error": {"message": …}}` (Anthropic, OpenAI) or
/// `[{"error": …}]` (Gemini), or `{"error": "…"}` (local servers).
fn error_message(v: &Value) -> Option<String> {
    let v = v.as_array().and_then(|a| a.first()).unwrap_or(v);
    let e = v.get("error")?;
    e.get("message").and_then(Value::as_str).or_else(|| e.as_str()).map(str::to_string)
}

/// A short request to see that the provider answers with these settings.
pub fn test(r: &Resolved) -> Result<String, String> {
    complete(r, "Answer with one short sentence.", "Say hello to a Kindle reader.", 200)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unparsable_file_is_kept_aside_before_saving() {
        let dir = std::env::temp_dir().join(format!("titos-ai-bad-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CONFIG_FILE), "provider = \"openai\"\n[openai\napi-key = \"sk-1\"").unwrap();
        let config = Config::load(&dir);
        config.save(&dir).unwrap();
        let aside: Vec<_> = fs::read_dir(&dir).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("ai.toml.bad-")).collect();
        assert_eq!(aside.len(), 1);
        assert!(fs::read_to_string(aside[0].path()).unwrap().contains("sk-1"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn reads_the_first_version() {
        let c = Config::parse("api-key = \"sk-ant-1\"\nmodel = \"claude-x\"\n").unwrap();
        assert_eq!(c.current().id, "anthropic");
        assert_eq!(c.get("anthropic").api_key, "sk-ant-1");
        let r = c.resolved("anthropic").unwrap();
        assert_eq!(r.model, "claude-x");
        assert_eq!(r.api_url, PROVIDERS[0].url);
        // Saved in the new form.
        let again = Config::parse(&c.to_toml()).unwrap();
        assert_eq!(again.get("anthropic").api_key, "sk-ant-1");
        let table: toml::Table = toml::from_str(&c.to_toml()).unwrap();
        assert!(!table.contains_key("api-key") && table.contains_key("anthropic"));
    }

    #[test]
    fn keeps_providers_apart() {
        let mut c = Config::parse("provider = \"gemini\"\n[gemini]\napi-key = \"g\"\n").unwrap();
        assert_eq!(c.current().id, "gemini");
        assert_eq!(c.resolved("gemini").unwrap().model, "gemini-2.5-flash");
        c.set("openai", ProviderConf { api_key: " o ".into(), ..Default::default() });
        c.set("gemini", ProviderConf::default());
        let again = Config::parse(&c.to_toml()).unwrap();
        assert_eq!(again.get("openai").api_key, "o");
        assert!(!again.has_key("gemini") || std::env::var("GEMINI_API_KEY").is_ok());
        assert_eq!(Config::parse("provider = \"nope\"").unwrap().current().id, "anthropic");
    }

    #[test]
    fn masks_keys() {
        assert_eq!(mask("sk-ant-api03-abcdefa3f9"), "sk-ant…a3f9");
        assert_eq!(mask("short"), "•••••");
    }

    #[test]
    fn reads_errors() {
        assert_eq!(error_message(&json!({"error": {"message": "bad key"}})).as_deref(), Some("bad key"));
        assert_eq!(error_message(&json!([{"error": {"message": "g"}}])).as_deref(), Some("g"));
        assert_eq!(error_message(&json!({"error": "local"})).as_deref(), Some("local"));
    }
}
