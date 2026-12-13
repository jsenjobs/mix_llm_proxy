//! Agent takeover against a fake home directory.

use std::fs;
use std::path::PathBuf;

use mix_core::config::{AgentConfig, Config, MappedModel, Target};
use mix_core::takeover::{self, AgentKind, TakeoverPaths, TakeoverStatus};

fn setup() -> (tempfile::TempDir, TakeoverPaths, Config) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::create_dir_all(home.join(".dsh/profiles/tui")).unwrap();
    fs::create_dir_all(home.join(".dsh-tui")).unwrap();
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".config/opencode")).unwrap();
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
    model.responses = vec![Target {
        provider: "p".into(),
        model: "remote".into(),
    }];
    model.context_window = Some(1_000_000);
    config.mapped_models.insert("m".into(), model);
    config.agents.codex = AgentConfig {
        enabled: true,
        mapped_models: vec!["m".into()],
        roles: [("default".to_string(), "m".to_string())].into_iter().collect(),
        ..Default::default()
    };
    config.agents.dsh = AgentConfig {
        enabled: true,
        mapped_models: vec!["m".into()],
        roles: [("default".to_string(), "m".to_string())].into_iter().collect(),
        ..Default::default()
    };
    // claude and opencode speak messages; give the model a messages chain.
    let mut messages = MappedModel::default();
    messages.messages = vec![Target {
        provider: "p".into(),
        model: "remote".into(),
    }];
    messages.context_window = Some(1_000_000);
    config.mapped_models.insert("m".into(), messages);
    config.agents.claude = AgentConfig {
        enabled: true,
        mapped_models: vec!["m".into()],
        roles: [("sonnet".to_string(), "m".to_string())]
            .into_iter()
            .collect(),
        ..Default::default()
    };
    config.agents.opencode = AgentConfig {
        enabled: true,
        mapped_models: vec!["m".into()],
        roles: [("default".to_string(), "m".to_string())].into_iter().collect(),
        ..Default::default()
    };
    (dir, paths, config)
}

const ORIGINAL_CODEX: &str = "model_provider = \"ccr\"\nmodel = \"ds\"\n\n[mcp_servers.x]\ncommand = \"y\"\n";

#[test]
fn codex_apply_is_idempotent_and_refuses_foreign_top_level_keys() {
    let (_dir, paths, mut config) = setup();
    let file = paths.codex_config();
    fs::write(&file, "model_provider = \"ccr\"\n").unwrap();
    // Conflict: someone else owns model_provider.
    let error = takeover::apply(&paths, &config, AgentKind::Codex).unwrap_err();
    assert!(error.to_string().contains("conflict"), "{error}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "model_provider = \"ccr\"\n");

    // A clean file applies, and applying twice changes nothing.
    fs::write(&file, "").unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    let first = fs::read_to_string(&file).unwrap();
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert_eq!(first, fs::read_to_string(&file).unwrap());
    assert_eq!(first.matches("# BEGIN mix_llm_proxy managed").count(), 1);
    assert!(first.contains("base_url = \"http://127.0.0.1:15722/v1\""));
    assert!(first.contains("wire_api = \"responses\""));
    assert!(first.contains("model = \"m\""));

    // A hand edit makes it drift.
    let drifted = first.replace("127.0.0.1:15722", "127.0.0.1:9999");
    fs::write(&file, drifted).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config).iter().find(|(k, _)| *k == AgentKind::Codex).unwrap().1,
        TakeoverStatus::Drifted
    );
    // Restoring the desired content fixes it.
    takeover::apply(&paths, &config, AgentKind::Codex).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config).iter().find(|(k, _)| *k == AgentKind::Codex).unwrap().1,
        TakeoverStatus::Applied
    );
    let _ = &mut config;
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
    assert_eq!(applied["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:15722");
    assert_eq!(applied["env"]["ANTHROPIC_AUTH_TOKEN"], "PROXY_MANAGED");
    // The configured sonnet role wins; the rest fall back to the single
    // mapped model, so every built-in role is routed.
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_SONNET_MODEL"], "m");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_OPUS_MODEL"], "m");
    assert_eq!(applied["env"]["ANTHROPIC_DEFAULT_HAIKU_MODEL"], "m");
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
    assert_eq!(ours["options"]["baseURL"], "http://127.0.0.1:15722/v1");
    assert_eq!(ours["options"]["apiKey"], "PROXY_MANAGED");
    assert!(ours["models"]["m"].is_object(), "{applied}");
    assert_eq!(applied["model"], "mix-llm-proxy/m");
    // The user's own provider stays.
    assert_eq!(applied["provider"]["mine"]["options"]["baseURL"], "https://mine");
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
    fs::write(&model_file, "{\"provider\": \"opencode\", \"model\": \"deepseek-v4.1-flash\"}").unwrap();

    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    let patch_text = fs::read_to_string(&patch).unwrap();
    assert!(patch_text.contains("mix-llm-proxy"));
    assert!(patch_text.contains("http://127.0.0.1:15722/v1"), "{patch_text}");
    assert!(patch_text.contains("anthropic-messages"));
    assert!(patch_text.contains("MIX_LLM_PROXY_API_KEY"));
    assert!(patch_text.contains("models:"), "manual routes need a model list:\n{patch_text}");
    assert!(patch_text.contains("id: m"));
    // The tui choice file decides what dsh-tui actually uses.
    let model_json: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&model_file).unwrap()).unwrap();
    assert_eq!(model_json["provider"], "mix-llm-proxy");
    assert_eq!(model_json["model"], "m");
    let credentials = fs::read_to_string(paths.dsh_credentials()).unwrap();
    assert!(credentials.contains("MIX_LLM_PROXY_API_KEY"));
    assert_eq!(
        takeover::status_all(&paths, &config).iter().find(|(k, _)| *k == AgentKind::Dsh).unwrap().1,
        TakeoverStatus::Applied
    );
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
    config.agents.dsh.profiles = vec!["missing".into()];
    let error = takeover::apply(&paths, &config, AgentKind::Dsh).unwrap_err();
    assert!(error.to_string().contains("not installed"), "{error}");
}

#[test]
fn dsh_revert_restores_all_three_files() {
    let (_dir, paths, config) = setup();
    let patch = paths.dsh_profile_patch("tui");
    let originals: Vec<(PathBuf, String)> = vec![
        (patch.clone(), "[]\n".to_string()),
        (paths.dsh_credentials(), "version: 1\nrecords: {}\n".to_string()),
        (paths.dsh_tui_model(), "{\"provider\":\"opencode\"}".to_string()),
    ];
    for (path, text) in &originals {
        fs::write(path, text).unwrap();
    }
    takeover::apply(&paths, &config, AgentKind::Dsh).unwrap();
    takeover::revert(&paths, AgentKind::Dsh).unwrap();
    for (path, text) in &originals {
        assert_eq!(&fs::read_to_string(path).unwrap(), text, "{}", path.display());
    }
}

#[test]
fn status_reports_not_installed_for_missing_dsh() {
    let (dir, paths, config) = setup();
    let _ = &config;
    fs::remove_dir_all(paths.home.join(".dsh")).unwrap();
    assert_eq!(
        takeover::status_all(&paths, &config).iter().find(|(k, _)| *k == AgentKind::Dsh).unwrap().1,
        TakeoverStatus::NotInstalled
    );
    let _ = dir;
}
