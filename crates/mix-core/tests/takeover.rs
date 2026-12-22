//! Agent takeover against a fake home directory.

use std::fs;
use std::path::PathBuf;

use mix_core::config::{AgentConfig, Config, HarnessConfigs, HarnessStatus, MappedModel, Target};
use mix_core::takeover::{self, AgentKind, TakeoverPaths, TakeoverStatus};

fn setup() -> (tempfile::TempDir, TakeoverPaths, Config) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join(".dsh/profiles/tui")).unwrap();
    fs::create_dir_all(home.join(".dsh-tui")).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".config/opencode")).unwrap();
    fs::create_dir_all(home.join(".gemini")).unwrap();
    fs::create_dir_all(home.join(".hermes")).unwrap();
    fs::create_dir_all(home.join(".openclaw")).unwrap();
    fs::create_dir_all(home.join(".pi/agent")).unwrap();
    fs::create_dir_all(home.join(".workbuddy")).unwrap();
    fs::create_dir_all(home.join(".codebuddy")).unwrap();
    fs::create_dir_all(home.join(".kimi-code")).unwrap();
    fs::create_dir_all(home.join(".grok")).unwrap();
    fs::create_dir_all(home.join(".minimax")).unwrap();
    fs::create_dir_all(home.join(".omp/agent")).unwrap();
    fs::create_dir_all(home.join(".qoder")).unwrap();
    fs::create_dir_all(home.join(".copilot")).unwrap();
    fs::create_dir_all(home.join(".zcode/v2")).unwrap();
    fs::create_dir_all(home.join(".gemini/config")).unwrap();
    let paths = TakeoverPaths {
        home: home.clone(),
        state: dir.path().join("state"),
    };
    let mut config = Config::default();
    config.providers.insert(
        "p".into(),
        mix_core::config::Provider {
            base_url: "http://up".into(),
            ..Default::default()
        },
    );
    let mut model = MappedModel::default();
    model.targets = vec![Target {
        provider: "p".into(),
        model: "remote".into(),
        ..Target::default()
    }];
    model.context_window = Some(1_000_000);
    config.mapped_models.insert("m".into(), model);
    for (harness, role) in [
        ("codex", "default"),
        ("dsh", "default"),
        ("claude", "sonnet"),
        ("opencode", "default"),
        ("gemini", "default"),
        ("hermes", "default"),
        ("openclaw", "default"),
        ("pi", ""),
        ("workbuddy", ""),
        ("codebuddy", ""),
        ("kimi", "default"),
        ("grokbuild", "default"),
        ("mcode", ""),
        ("omp", ""),
        ("qoder", "default"),
        ("copilot", ""),
        ("zcode", "default"),
        ("agy", ""),
    ] {
        config.agents.set(harness, one_profile(role, "m"));
    }
    (dir, paths, config)
}

fn one_profile(role: &str, model: &str) -> HarnessConfigs {
    HarnessConfigs {
        configs: vec![AgentConfig {
            name: "default".into(),
            status: HarnessStatus::Takeover,
            mapped_models: vec![model.into()],
            roles: if role.is_empty() {
                Default::default()
            } else {
                [(role.to_string(), model.to_string())]
                    .into_iter()
                    .collect()
            },
            ..AgentConfig::default()
        }],
    }
}

const ORIGINAL_CODEX: &str =
    "model_provider = \"ccr\"\nmodel = \"ds\"\n\n[mcp_servers.x]\ncommand = \"y\"\n";

#[test]
fn codex_apply_is_idempotent_and_refuses_foreign_top_level_keys() {
    let (_dir, paths, mut config) = setup();
    let file = paths.codex_config();
    fs::write(&file, "model_provider = \"ccr\"\n").unwrap();
    // Conflict: someone else owns model_provider.
    let error = takeover::apply(&paths, &config, AgentKind::Codex).unwrap_err();
    assert!(error.to_string().contains("conflict"), "{error}");
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "model_provider = \"ccr\"\n"
    );

    // A clean file applies, and applying twice changes nothing.
    fs::write(&file, "").unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert_eq!(first, fs::read_to_string(&file).unwrap());
    assert_eq!(first.matches("# BEGIN mix_llm_proxy managed").count(), 1);
    assert!(first.contains("base_url = \"http://127.0.0.1:15722/codex/default/v1\""));
    assert!(first.contains("wire_api = \"responses\""));
    assert!(first.contains("model = \"m\""));
    // Codex reads its model list from `model_catalog_json`, so takeover must
    // point at the catalog it wrote and the catalog must list the proxy model
    // with the mapped context window.
    let catalog = paths.codex_model_catalog();
    assert!(first.contains(&format!("model_catalog_json = \"{}\"", catalog.display())));
    let parsed_catalog: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&catalog).unwrap()).unwrap();
    assert_eq!(parsed_catalog["models"][0]["slug"], "m");
    assert_eq!(parsed_catalog["models"][0]["display_name"], "m");
    assert_eq!(parsed_catalog["models"][0]["context_window"], 1_000_000);
    // The selector keys must stay top-level, not end up inside the managed
    // provider table (Codex ignores them there).
    let parsed: toml::Value = toml::from_str(&first).unwrap();
    assert_eq!(
        parsed.get("model_provider").and_then(toml::Value::as_str),
        Some("mix-llm-proxy")
    );
    assert_eq!(parsed.get("model").and_then(toml::Value::as_str), Some("m"));
    let provider = &parsed["model_providers"]["mix-llm-proxy"];
    assert!(provider.get("model").is_none(), "{first}");
    assert!(provider.get("model_provider").is_none(), "{first}");

    // A hand edit makes it drift.
    let drifted = first.replace("127.0.0.1:15722", "127.0.0.1:9999");
    fs::write(&file, drifted).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Codex)
            .unwrap()
            .1,
        TakeoverStatus::Drifted
    );
    // Restoring the desired content fixes it.
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Codex)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    let _ = &mut config;
}

#[test]
fn codex_apply_repairs_legacy_nested_selector_keys() {
    let (_dir, paths, config) = setup();
    let file = paths.codex_config();
    // Older builds emitted the managed provider table before the top-level
    // keys, so Codex parsed `model`/`model_provider` as provider fields and
    // ignored them. Re-applying must lift them back to the top level.
    fs::write(
        &file,
        "# BEGIN mix_llm_proxy managed\n\
[model_providers.mix-llm-proxy]\n\
name = \"mix-llm-proxy\"\n\
base_url = \"http://127.0.0.1:9999/codex/default/v1\"\n\
wire_api = \"responses\"\n\
# END mix_llm_proxy managed\n\
\n\
model_provider = \"mix-llm-proxy\"\n\
model = \"m\"\n",
    )
    .unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    let text = fs::read_to_string(&file).unwrap();
    let parsed: toml::Value = toml::from_str(&text).unwrap();
    assert_eq!(parsed["model_provider"].as_str(), Some("mix-llm-proxy"));
    assert_eq!(parsed["model"].as_str(), Some("m"));
    assert!(parsed["model_catalog_json"].as_str().is_some(), "{text}");
    let provider = &parsed["model_providers"]["mix-llm-proxy"];
    assert!(provider.get("model").is_none(), "{text}");
    assert!(provider.get("model_provider").is_none(), "{text}");
    assert!(
        provider["base_url"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:15722/codex/default/v1")
    );
}

#[test]
fn codex_revert_restores_previous_bytes() {
    let (_dir, paths, config) = setup();
    let file = paths.codex_config();
    fs::write(&file, ORIGINAL_CODEX).unwrap();
    // The sample has a foreign model_provider, so apply refuses; clear it first.
    fs::write(&file, "[mcp_servers.x]\ncommand = \"y\"\n").unwrap();
    let original = fs::read_to_string(&file).unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert!(fs::read_to_string(&file).unwrap().contains("mix-llm-proxy"));
    takeover::revert(&paths, AgentKind::Codex).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert!(!paths.codex_model_catalog().exists());
}

#[test]
fn claude_apply_edits_only_the_env_block_and_revert_restores() {
    let (_dir, paths, config) = setup();
    let file = paths.claude_settings();
    let original = r#"{
  "hooks": { "PreToolUse": [] },
  "env": { "TZ": "UTC", "ANTHROPIC_BASE_URL": "http://127.0.0.1:15721" }
}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Claude).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        applied["env"]["ANTHROPIC_BASE_URL"],
        "http://127.0.0.1:15722/claude/default"
    );
    assert_eq!(applied["env"]["ANTHROPIC_AUTH_TOKEN"], "PROXY_MANAGED");
    // The configured sonnet role wins; the rest fall back to the single
    // mapped model, so every built-in role is routed.
    // `m` has a 1M context window, so the `[1m]` suffix tells Claude Code
    // the real window; the gateway strips it before routing.
    assert_eq!(applied["env"]["ANTHROPIC_MODEL"], "m[1m]");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"], "m[1m]");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "m[1m]");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_FABLE_MODEL"], "m[1m]");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "m[1m]");
    // Values we do not own survive untouched.
    assert_eq!(applied["env"]["TZ"], "UTC");
    assert!(applied["hooks"]["PreToolUse"].is_array());
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Claude)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    // A hand edit that points elsewhere reads as drift, not applied.
    let drifted = fs::read_to_string(&file).unwrap().replace("15722", "9999");
    fs::write(&file, drifted).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Claude)
            .unwrap()
            .1,
        TakeoverStatus::Drifted
    );
    takeover::revert(&paths, AgentKind::Claude).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn claude_apply_replaces_stale_primary_and_legacy_role_models() {
    let (_dir, paths, config) = setup();
    let file = paths.claude_settings();
    let original = r#"{
  "env": {
    "ANTHROPIC_MODEL": "deepseek-v4-pro[1m]",
    "ANTHROPIC_DEFAULT_SONNET_MODEL_NAME": "old-sonnet",
    "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME": "old-opus",
    "ANTHROPIC_DEFAULT_FABLE_MODEL_NAME": "old-fable",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL_NAME": "old-haiku",
    "CLAUDE_CODE_SUBAGENT_MODEL": "deepseek-v4.1-flash[1m]"
  }
}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Claude).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let env = &applied["env"];
    // The primary model follows the `default` role, not a leftover value.
    assert_eq!(env["ANTHROPIC_MODEL"], "m[1m]");
    for role in ["SONNET", "OPUS", "FABLE", "HAIKU"] {
        assert_eq!(env[format!("ANTHROPIC_DEFAULT_{role}_MODEL")], "m[1m]");
        assert_eq!(env[format!("ANTHROPIC_DEFAULT_{role}_MODEL_NAME")], "m[1m]");
    }
    assert!(env.get("CLAUDE_CODE_SUBAGENT_MODEL").is_none());
    takeover::revert(&paths, AgentKind::Claude).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn claude_apply_is_idempotent() {
    let (_dir, paths, config) = setup();
    let file = paths.claude_settings();
    fs::write(&file, "{}").unwrap();
    takeover::apply(&paths, &config, AgentKind::Claude).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    takeover::apply(&paths, &config, AgentKind::Claude).unwrap();
    assert_eq!(first, fs::read_to_string(&file).unwrap());
}

#[test]
fn opencode_apply_adds_a_provider_and_selects_its_model() {
    let (_dir, paths, config) = setup();
    let file = paths.opencode_config();
    let original = r#"{
  "$schema": "https://opencode.ai/config.json",
  "provider": { "mine": { "npm": "@ai-sdk/openai-compatible", "options": { "baseURL": "https://mine" } } }
}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Opencode).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = &applied["provider"]["mix-llm-proxy"];
    assert_eq!(ours["npm"], "@ai-sdk/openai-compatible");
    assert_eq!(
        ours["options"]["baseURL"],
        "http://127.0.0.1:15722/opencode/default/v1"
    );
    assert_eq!(ours["options"]["apiKey"], "PROXY_MANAGED");
    assert!(ours["models"]["m"].is_object(), "{applied}");
    assert_eq!(applied["model"], "mix-llm-proxy/m");
    // The user's own provider stays.
    assert_eq!(
        applied["provider"]["mine"]["options"]["baseURL"],
        "https://mine"
    );
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Opencode)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Opencode).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn dsh_apply_writes_route_credentials_and_model_choice() {
    let (_dir, paths, config) = setup();
    let patch = paths.dsh_profile_patch("tui");
    fs::write(&patch, "[]\n").unwrap();
    let model_file = paths.dsh_tui_model();
    fs::write(
        &model_file,
        "{\"provider\": \"opencode\", \"model\": \"deepseek-v4.1-flash\"}",
    )
    .unwrap();

    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    let patch_text = fs::read_to_string(&patch).unwrap();
    assert!(patch_text.contains("mix-llm-proxy"));
    assert!(patch_text.contains("anthropic-messages"));
    assert!(patch_text.contains("MIX_LLM_PROXY_API_KEY"));
    let entries: Vec<serde_yaml::Value> = serde_yaml::from_str(&patch_text).unwrap();
    let provider = entries
        .iter()
        .find(|entry| entry.get("id").and_then(serde_yaml::Value::as_str) == Some("llm-pi-ai"))
        .and_then(|entry| entry.get("config"))
        .and_then(|config| config.get("providers"))
        .and_then(|providers| providers.get("mix-llm-proxy"))
        .expect("mix-llm-proxy provider");
    // pi-ai's Anthropic client appends /v1/messages to baseURL.
    assert_eq!(
        provider.get("baseURL").and_then(serde_yaml::Value::as_str),
        Some("http://127.0.0.1:15722/dsh/default"),
        "{patch_text}"
    );
    let model = provider
        .get("models")
        .and_then(|models| models.get(0))
        .expect("model entry");
    assert_eq!(
        model.get("id").and_then(serde_yaml::Value::as_str),
        Some("m")
    );
    let efforts = model
        .get("reasoningEfforts")
        .and_then(serde_yaml::Value::as_mapping)
        .expect("reasoningEfforts");
    assert_eq!(efforts.get("off"), Some(&serde_yaml::Value::Null));
    assert_eq!(
        efforts.get("low").and_then(serde_yaml::Value::as_str),
        Some("low")
    );
    assert_eq!(
        efforts.get("high").and_then(serde_yaml::Value::as_str),
        Some("high")
    );
    assert_eq!(
        efforts.get("max").and_then(serde_yaml::Value::as_str),
        Some("max")
    );
    // The tui choice file decides what dsh-tui actually uses.
    let model_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&model_file).unwrap()).unwrap();
    assert_eq!(model_json["provider"], "mix-llm-proxy");
    assert_eq!(model_json["model"], "m");
    let credentials = fs::read_to_string(paths.dsh_credentials()).unwrap();
    assert!(credentials.contains("MIX_LLM_PROXY_API_KEY"));
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Dsh)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
}

#[test]
fn dsh_apply_stores_the_api_key_as_a_credential_ref() {
    let (_dir, paths, config) = setup();
    let patch = paths.dsh_profile_patch("tui");
    fs::write(&patch, "[]\n").unwrap();
    // Existing dsh stores keep working, and a record written by the old
    // adapter (bare env-var name under `records`) is migrated away.
    fs::write(
        paths.dsh_credentials(),
        "version: 1\nrefs:\n  KEEP: keep\nrecords:\n  client-connection/browser-session:\n    kind: grant\n    payload:\n      version: 1\n      secret: s\n  MIX_LLM_PROXY_API_KEY:\n    kind: api-key\n    payload:\n      value: stale\n",
    )
    .unwrap();

    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    let text = fs::read_to_string(paths.dsh_credentials()).unwrap();
    let doc: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
    let token = takeover::inbound_token(&config);
    assert_eq!(
        doc.get("version").and_then(serde_yaml::Value::as_i64),
        Some(1)
    );
    let refs = doc
        .get("refs")
        .and_then(serde_yaml::Value::as_mapping)
        .unwrap();
    assert_eq!(
        refs.get("MIX_LLM_PROXY_API_KEY")
            .and_then(serde_yaml::Value::as_str),
        Some(token.as_str()),
        "{text}"
    );
    assert_eq!(
        refs.get("KEEP").and_then(serde_yaml::Value::as_str),
        Some("keep"),
        "{text}"
    );
    let records = doc
        .get("records")
        .and_then(serde_yaml::Value::as_mapping)
        .unwrap();
    assert!(records.get("MIX_LLM_PROXY_API_KEY").is_none(), "{text}");
    assert_eq!(
        records
            .get("client-connection/browser-session")
            .and_then(|record| record.get("kind"))
            .and_then(serde_yaml::Value::as_str),
        Some("grant"),
        "{text}"
    );
}

#[test]
fn dsh_apply_covers_all_installed_profiles_and_reverts_each() {
    let (_dir, paths, config) = setup();
    let tui = paths.dsh_profile_patch("tui");
    fs::write(&tui, "[]\n").unwrap();
    let originals = [
        (
            "web",
            "- id: ui-settings-general\n  config:\n    profile: web\n",
        ),
        ("desktop", "[]\n"),
        ("headless", "- id: x\n  config:\n    k: headless\n"),
        ("acp", "[]\n"),
    ];
    for (profile, text) in originals {
        let path = paths.dsh_profile_patch(profile);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
    }

    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    for profile in ["tui", "web", "desktop", "headless", "acp"] {
        let text = fs::read_to_string(paths.dsh_profile_patch(profile)).unwrap();
        assert!(text.contains("mix-llm-proxy"), "{profile}: {text}");
        assert!(
            text.contains("baseURL: http://127.0.0.1:15722/dsh/default"),
            "{profile}: {text}"
        );
        assert!(text.contains("reasoningEfforts"), "{profile}: {text}");
        assert_eq!(
            takeover::status_all(&paths, &config)
                .iter()
                .find(|(k, _)| *k == AgentKind::Dsh)
                .unwrap()
                .1,
            TakeoverStatus::Applied
        );
    }
    let web = fs::read_to_string(paths.dsh_profile_patch("web")).unwrap();
    assert!(
        web.contains("profile: web"),
        "web patch not preserved: {web}"
    );

    takeover::revert(&paths, AgentKind::Dsh).unwrap();
    assert_eq!(
        fs::read_to_string(paths.dsh_profile_patch("tui")).unwrap(),
        "[]\n"
    );
    for (profile, text) in originals {
        assert_eq!(
            fs::read_to_string(paths.dsh_profile_patch(profile)).unwrap(),
            text,
            "{profile}"
        );
    }
}

#[test]
fn dsh_refuses_js_tags_and_missing_profiles() {
    let (_dir, paths, config) = setup();
    let patch = paths.dsh_profile_patch("tui");
    fs::write(&patch, "- id: x\n  config:\n    v: !!js '1+1'\n").unwrap();
    let before = fs::read_to_string(&patch).unwrap();
    let error = takeover::apply(&paths, &config, AgentKind::Dsh).unwrap_err();
    assert!(error.to_string().contains("!!js"), "{error}");
    assert_eq!(fs::read_to_string(&patch).unwrap(), before);

    let mut config = config.clone();
    config.agents.get_mut("dsh").unwrap().configs[0].profiles = vec!["missing".into()];
    let error = takeover::apply(&paths, &config, AgentKind::Dsh).unwrap_err();
    assert!(error.to_string().contains("not installed"), "{error}");
}

#[test]
fn dsh_revert_restores_all_three_files() {
    let (_dir, paths, config) = setup();
    let patch = paths.dsh_profile_patch("tui");
    let originals: Vec<(PathBuf, String)> = vec![
        (patch.clone(), "[]\n".to_string()),
        (
            paths.dsh_credentials(),
            "version: 1\nrecords: {}\n".to_string(),
        ),
        (
            paths.dsh_tui_model(),
            "{\"provider\":\"opencode\"}".to_string(),
        ),
    ];
    for (path, text) in &originals {
        fs::write(path, text).unwrap();
    }
    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    takeover::revert(&paths, AgentKind::Dsh).unwrap();
    for (path, text) in &originals {
        assert_eq!(
            &fs::read_to_string(path).unwrap(),
            text,
            "{}",
            path.display()
        );
    }
}

#[test]
fn status_reports_not_installed_for_missing_dsh() {
    let (dir, paths, config) = setup();
    let _ = &config;
    fs::remove_dir_all(paths.home.join(".dsh")).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Dsh)
            .unwrap()
            .1,
        TakeoverStatus::NotInstalled
    );
    let _ = dir;
}

#[test]
fn openclaw_apply_adds_provider_and_primary_model() {
    let (_dir, paths, config) = setup();
    let file = paths.openclaw_config();
    let original = r#"{
  "models": {
    "providers": {
      "mine": { "baseUrl": "https://mine", "api": "openai-completions" }
    }
  }
}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Openclaw).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = &applied["models"]["providers"]["mix-llm-proxy"];
    assert_eq!(
        ours["baseUrl"],
        "http://127.0.0.1:15722/openclaw/default/v1"
    );
    assert_eq!(ours["api"], "openai-completions");
    assert_eq!(ours["apiKey"], "PROXY_MANAGED");
    assert_eq!(ours["models"][0]["id"], "m");
    assert_eq!(
        applied["agents"]["defaults"]["model"]["primary"],
        "mix-llm-proxy/m"
    );
    assert_eq!(
        applied["models"]["providers"]["mine"]["baseUrl"],
        "https://mine"
    );
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Openclaw)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Openclaw).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn pi_apply_adds_provider_and_selects_it_in_settings() {
    let (_dir, paths, config) = setup();
    let file = paths.pi_models();
    let settings = paths.pi_settings();
    let original = r#"{
  "providers": {
    "mine": { "baseUrl": "https://mine", "api": "openai-completions", "models": [] }
  }
}"#;
    fs::write(&file, original).unwrap();
    fs::write(&settings, r#"{"theme": "dark"}"#).unwrap();
    takeover::apply(&paths, &config, AgentKind::Pi).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = &applied["providers"]["mix-llm-proxy"];
    assert_eq!(ours["baseUrl"], "http://127.0.0.1:15722/pi/default/v1");
    assert_eq!(ours["api"], "openai-completions");
    assert_eq!(ours["models"][0]["id"], "m");
    assert_eq!(applied["providers"]["mine"]["baseUrl"], "https://mine");
    let applied_settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(applied_settings["defaultProvider"], "mix-llm-proxy");
    assert_eq!(applied_settings["defaultModel"], "m");
    assert_eq!(applied_settings["theme"], "dark");
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Pi)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Pi).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert_eq!(
        fs::read_to_string(&settings).unwrap(),
        r#"{"theme": "dark"}"#
    );
}

#[test]
fn hermes_apply_writes_provider_and_default_model() {
    let (_dir, paths, config) = setup();
    let file = paths.hermes_config();
    let original = "custom_providers:\n- name: mine\n  base_url: https://mine\n  api_key: mine\n  model: old\n  models:\n    old:\n      name: old\nmodel:\n  provider: mine\n  default: old\n";
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Hermes).unwrap();
    let applied: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = applied["custom_providers"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|entry| entry["name"].as_str() == Some("mix-llm-proxy"))
        .unwrap();
    assert_eq!(ours["base_url"], "http://127.0.0.1:15722/hermes/default/v1");
    assert_eq!(ours["api_key"], "PROXY_MANAGED");
    assert_eq!(ours["model"], "m");
    assert!(ours["models"]["m"].is_mapping());
    assert_eq!(applied["model"]["provider"], "mix-llm-proxy");
    assert_eq!(applied["model"]["default"], "m");
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Hermes)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Hermes).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn gemini_apply_writes_native_gateway_env_and_selects_auth_type() {
    let (_dir, paths, config) = setup();
    let file = paths.gemini_env();
    let settings = paths.gemini_settings();
    let original = "USER_SETTING=keep\nGEMINI_MODEL=old\n";
    let original_settings = r#"{"theme": "dark"}"#;
    fs::write(&file, original).unwrap();
    fs::write(&settings, original_settings).unwrap();
    takeover::apply(&paths, &config, AgentKind::Gemini).unwrap();
    let applied = fs::read_to_string(&file).unwrap();
    assert!(applied.contains("USER_SETTING=keep"));
    assert!(applied.contains("GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:15722/gemini/default"));
    assert!(applied.contains("GEMINI_API_KEY=PROXY_MANAGED"));
    assert!(applied.contains("GEMINI_MODEL=m"));
    let applied_settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(
        applied_settings["security"]["auth"]["selectedType"],
        "gemini-api-key"
    );
    assert_eq!(applied_settings["theme"], "dark");
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Gemini)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Gemini).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert_eq!(fs::read_to_string(&settings).unwrap(), original_settings);
}

#[test]
fn workbuddy_apply_adds_managed_custom_models_and_restores() {
    let (_dir, paths, config) = setup();
    let file = paths.workbuddy_models();
    let original = r#"{
  "models": [{"id": "mine", "url": "https://mine/v1/chat/completions"}],
  "extra": true
}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Workbuddy).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = applied["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["ccSwitchProviderId"] == "mix-llm-proxy")
        .unwrap();
    assert_eq!(ours["id"], "m");
    assert_eq!(
        ours["url"],
        "http://127.0.0.1:15722/workbuddy/default/v1/chat/completions"
    );
    assert_eq!(ours["apiKey"], "PROXY_MANAGED");
    assert!(
        applied["models"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["id"] == "mine")
    );
    assert_eq!(applied["extra"], true);
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Workbuddy)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Workbuddy).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn codebuddy_apply_adds_managed_custom_models_and_restores() {
    let (_dir, paths, config) = setup();
    let file = paths.codebuddy_models();
    let original =
        r#"{"models":[{"id":"mine","url":"https://mine/v1/chat/completions"}],"extra":1}"#;
    fs::write(&file, original).unwrap();
    takeover::apply(&paths, &config, AgentKind::Codebuddy).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    let ours = applied["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["ccSwitchProviderId"] == "mix-llm-proxy")
        .unwrap();
    assert_eq!(ours["id"], "m");
    assert_eq!(
        ours["url"],
        "http://127.0.0.1:15722/codebuddy/default/v1/chat/completions"
    );
    assert_eq!(applied["extra"], 1);
    let applied_settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(paths.codebuddy_settings()).unwrap()).unwrap();
    assert_eq!(applied_settings["model"], "m");
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Codebuddy)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Codebuddy).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert!(!paths.codebuddy_settings().exists());
}

#[test]
fn latest_ccswitch_harness_adapters_write_their_native_configs() {
    let (_dir, paths, config) = setup();
    for kind in [
        AgentKind::Kimi,
        AgentKind::Grokbuild,
        AgentKind::Mcode,
        AgentKind::Omp,
        AgentKind::Qoder,
        AgentKind::Copilot,
        AgentKind::Zcode,
        AgentKind::Agy,
    ] {
        takeover::apply(&paths, &config, kind)
            .unwrap_or_else(|error| panic!("{} apply failed: {error}", kind.display_name()));
        let status = takeover::status_all(&paths, &config)
            .iter()
            .find(|(candidate, _)| *candidate == kind)
            .unwrap()
            .1
            .clone();
        assert_eq!(status, TakeoverStatus::Applied, "{}", kind.display_name());
    }
}

#[test]
fn claude_omits_the_suffix_when_the_window_is_not_one_million() {
    let (_dir, paths, mut config) = setup();
    config.mapped_models.get_mut("m").unwrap().context_window = Some(200_000);
    let file = paths.claude_settings();
    fs::write(&file, "{}").unwrap();
    takeover::apply(&paths, &config, AgentKind::Claude).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(applied["env"]["ANTHROPIC_MODEL"], "m");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"], "m");
}

#[test]
fn mapped_model_without_a_window_defaults_to_one_million() {
    let model: MappedModel = toml::from_str(
        r#"
[[targets]]
provider = "p"
model = "remote"
"#,
    )
    .unwrap();
    assert_eq!(model.context_window, Some(1_000_000));
    assert_eq!(model.context_window_or_default(), 1_000_000);
    let explicit: MappedModel = toml::from_str(
        r#"
context_window = 200000
[[targets]]
provider = "p"
model = "remote"
"#,
    )
    .unwrap();
    assert_eq!(explicit.context_window, Some(200_000));
}

#[test]
fn every_harness_takeover_writes_the_context_window() {
    let (_dir, paths, config) = setup();
    let text = |path: &std::path::Path| fs::read_to_string(path).unwrap();

    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert!(text(&paths.codex_config()).contains("model_providers.mix-llm-proxy"));

    takeover::apply(&paths, &config, AgentKind::Openclaw).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text(&paths.openclaw_config())).unwrap();
    assert_eq!(
        doc["models"]["providers"]["mix-llm-proxy"]["models"][0]["contextWindow"],
        1_000_000
    );

    takeover::apply(&paths, &config, AgentKind::Opencode).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text(&paths.opencode_config())).unwrap();
    assert_eq!(
        doc["provider"]["mix-llm-proxy"]["models"]["m"]["limit"]["context"],
        1_000_000
    );

    takeover::apply(&paths, &config, AgentKind::Pi).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text(&paths.pi_models())).unwrap();
    assert_eq!(
        doc["providers"]["mix-llm-proxy"]["models"][0]["contextWindow"],
        1_000_000
    );

    takeover::apply(&paths, &config, AgentKind::Qoder).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&text(&paths.qoder_settings())).unwrap();
    assert_eq!(
        doc["providers"]["mix-llm-proxy"]["models"][0]["contextWindow"],
        1_000_000
    );

    takeover::apply(&paths, &config, AgentKind::Kimi).unwrap();
    let doc: toml::Value = toml::from_str(&text(&paths.kimi_config())).unwrap();
    assert_eq!(
        doc["models"]["mix-llm-proxy/m"]["max_context_size"],
        toml::Value::Integer(1_000_000)
    );

    takeover::apply(&paths, &config, AgentKind::Grokbuild).unwrap();
    let doc: toml::Value = toml::from_str(&text(&paths.grok_config())).unwrap();
    assert_eq!(
        doc["model"]["mix-llm-proxy/m"]["context_window"],
        toml::Value::Integer(1_000_000)
    );

    takeover::apply(&paths, &config, AgentKind::Mcode).unwrap();
    let doc: serde_yaml::Value = serde_yaml::from_str(&text(&paths.mcode_config())).unwrap();
    assert_eq!(
        doc["custom_provider"]["mix-llm-proxy"]["models"]["m"]["context_window"],
        1_000_000
    );
    assert_eq!(doc["defaultModel"], "custom_provider:mix-llm-proxy/m");

    takeover::apply(&paths, &config, AgentKind::Hermes).unwrap();
    let doc: serde_yaml::Value = serde_yaml::from_str(&text(&paths.hermes_config())).unwrap();
    assert_eq!(
        doc["custom_providers"][0]["models"]["m"]["context_window"],
        1_000_000
    );
}

#[test]
fn copilot_apply_selects_managed_model_in_settings_and_restores() {
    let (_dir, paths, config) = setup();
    let file = paths.copilot_providers();
    let settings = paths.copilot_settings();
    let original = r#"{"providers":[],"models":[],"extra":2}"#;
    fs::write(&file, original).unwrap();
    fs::write(&settings, r#"{"theme":"dark"}"#).unwrap();
    takeover::apply(&paths, &config, AgentKind::Copilot).unwrap();
    let applied: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(
        applied["providers"][0]["baseUrl"],
        "http://127.0.0.1:15722/copilot/default/v1"
    );
    assert_eq!(applied["extra"], 2);
    let applied_settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&settings).unwrap()).unwrap();
    assert_eq!(applied_settings["model"], "mix-llm-proxy/m");
    assert_eq!(applied_settings["theme"], "dark");
    assert_eq!(
        takeover::status_all(&paths, &config)
            .iter()
            .find(|(k, _)| *k == AgentKind::Copilot)
            .unwrap()
            .1,
        TakeoverStatus::Applied
    );
    takeover::revert(&paths, AgentKind::Copilot).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert_eq!(
        fs::read_to_string(&settings).unwrap(),
        r#"{"theme":"dark"}"#
    );
}
