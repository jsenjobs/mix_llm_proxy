//! Rhai scripts that decide whether a response should trigger failover.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rhai::{AST, Dynamic, Engine, Scope};

use crate::config::ValidationError;

/// What a script (or its absence) decided.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScriptDecision {
    pub transfer: bool,
    /// The decision came from a script, not from the default rule.
    pub from_script: bool,
    pub error: Option<String>,
}

/// Everything a script can see about one upstream attempt.
#[derive(Clone, Debug, Default)]
pub struct ScriptInput<'a> {
    pub status: u16,
    pub error_message: &'a str,
    pub body: &'a str,
    /// Parsed request JSON. Only supplied when a request script is
    /// configured; response scripts and scriptless requests leave it `None`.
    pub json: Option<&'a serde_json::Value>,
    pub headers: &'a [(String, String)],
    pub provider: &'a str,
    pub model: &'a str,
    pub attempt: u32,
    pub first_token_ms: i64,
}

const MAX_OPERATIONS: u64 = 100_000;
const MAX_DURATION: Duration = Duration::from_millis(10);

/// Compiled request/response scripts: one per mapped model plus global defaults.
#[derive(Default)]
pub struct Scripts {
    compiled_request: BTreeMap<String, AST>,
    compiled_response: BTreeMap<String, AST>,
    default_request: Option<AST>,
    default_response: Option<AST>,
}

impl Scripts {
    pub fn compile(cfg: &crate::config::Config) -> Result<Scripts, Vec<ValidationError>> {
        let mut errors = Vec::new();
        let engine = engine();
        let mut compile_optional = |source: &Option<String>, field: String| match source {
            Some(source) => match engine.compile(source) {
                Ok(ast) => Some(ast),
                Err(error) => {
                    errors.push(ValidationError::new(field, error.to_string()));
                    None
                }
            },
            None => None,
        };
        let default_request = compile_optional(
            &cfg.failover.default_request_script,
            "failover.default_request_script".into(),
        );
        let default_response = compile_optional(
            &cfg.failover.default_script,
            "failover.default_script".into(),
        );
        let mut compiled_request = BTreeMap::new();
        let mut compiled_response = BTreeMap::new();
        for (name, model) in &cfg.mapped_models {
            if let Some(ast) = compile_optional(
                &model.request_script,
                format!("mapped_models.{name}.request_script"),
            ) {
                compiled_request.insert(name.clone(), ast);
            }
            if let Some(ast) = compile_optional(
                &model.response_script,
                format!("mapped_models.{name}.response_script"),
            ) {
                compiled_response.insert(name.clone(), ast);
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Scripts {
            compiled_request,
            compiled_response,
            default_request,
            default_response,
        })
    }

    /// Legacy test helper: source is a response intercept script.
    pub fn from_source(source: &str) -> Result<Scripts, String> {
        let ast = engine().compile(source).map_err(|e| e.to_string())?;
        Ok(Scripts {
            compiled_request: BTreeMap::new(),
            compiled_response: BTreeMap::new(),
            default_request: None,
            default_response: Some(ast),
        })
    }

    pub fn has_response_script(&self, mapped_model: &str) -> bool {
        self.compiled_response.contains_key(mapped_model) || self.default_response.is_some()
    }

    pub fn has_request_script(&self, mapped_model: &str) -> bool {
        self.compiled_request.contains_key(mapped_model) || self.default_request.is_some()
    }

    pub fn should_transfer_response(
        &self,
        mapped_model: &str,
        input: &ScriptInput<'_>,
    ) -> ScriptDecision {
        self.evaluate(
            self.compiled_response
                .get(mapped_model)
                .or(self.default_response.as_ref()),
            input,
            false,
        )
    }

    /// Backward-compatible alias: old scripts were response interceptors.
    pub fn should_transfer(&self, mapped_model: &str, input: &ScriptInput<'_>) -> ScriptDecision {
        self.should_transfer_response(mapped_model, input)
    }

    pub fn should_transfer_request(
        &self,
        mapped_model: &str,
        input: &ScriptInput<'_>,
    ) -> ScriptDecision {
        self.evaluate(
            self.compiled_request
                .get(mapped_model)
                .or(self.default_request.as_ref()),
            input,
            true,
        )
    }

    fn evaluate(
        &self,
        ast: Option<&AST>,
        input: &ScriptInput<'_>,
        with_request: bool,
    ) -> ScriptDecision {
        let Some(ast) = ast else {
            return ScriptDecision::default();
        };
        let engine = engine();
        let mut scope = Scope::new();
        scope.push_constant("status", i64::from(input.status));
        scope.push_constant("error_message", input.error_message.to_string());
        scope.push_constant("body", truncate(input.body, 256 * 1024));
        if with_request {
            let request = input.json.map(json_to_dynamic).unwrap_or(Dynamic::UNIT);
            scope.push_constant("request", request);
        }
        let mut headers = rhai::Map::new();
        for (name, value) in input.headers {
            headers.insert(name.to_lowercase().into(), Dynamic::from(value.clone()));
        }
        scope.push_constant("headers", headers);
        scope.push_constant("provider", input.provider.to_string());
        scope.push_constant("model", input.model.to_string());
        scope.push_constant("attempt", i64::from(input.attempt));
        scope.push_constant("first_token_ms", input.first_token_ms);
        let started = Instant::now();
        let mut engine = engine;
        engine.on_progress(move |_| {
            if started.elapsed() > MAX_DURATION {
                Some(Dynamic::UNIT)
            } else {
                None
            }
        });
        match engine.eval_ast_with_scope::<bool>(&mut scope, ast) {
            Ok(value) => ScriptDecision {
                transfer: value,
                from_script: true,
                error: None,
            },
            Err(error) => ScriptDecision {
                transfer: false,
                from_script: true,
                error: Some(error.to_string()),
            },
        }
    }
}

/// Convert a serde JSON value into the Rhai value a script reads as
/// `request`: maps support `request["field"]` and nested indexes.
fn json_to_dynamic(value: &serde_json::Value) -> Dynamic {
    match value {
        serde_json::Value::Null => Dynamic::UNIT,
        serde_json::Value::Bool(value) => Dynamic::from_bool(*value),
        serde_json::Value::Number(number) => number
            .as_i64()
            .map(Dynamic::from_int)
            .or_else(|| number.as_f64().map(Dynamic::from_float))
            .unwrap_or(Dynamic::UNIT),
        serde_json::Value::String(text) => Dynamic::from(text.clone()),
        serde_json::Value::Array(items) => {
            Dynamic::from_array(items.iter().map(json_to_dynamic).collect())
        }
        serde_json::Value::Object(object) => {
            let mut map = rhai::Map::new();
            for (key, value) in object {
                map.insert(key.as_str().into(), json_to_dynamic(value));
            }
            Dynamic::from_map(map)
        }
    }
}

fn truncate(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((index, _)) => text[..index].to_string(),
        None => text.to_string(),
    }
}

fn engine() -> Engine {
    let mut engine = Engine::new();
    engine.set_max_operations(MAX_OPERATIONS);
    engine.set_max_string_size(512 * 1024);
    engine.set_max_array_size(10_000);
    engine.set_max_map_size(10_000);
    engine
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_with(status: u16, body: &'static str) -> ScriptInput<'static> {
        ScriptInput {
            status,
            body,
            first_token_ms: -1,
            ..ScriptInput::default()
        }
    }

    #[test]
    fn script_transfers_on_status_or_body() {
        let scripts =
            Scripts::from_source(r#"status == 500 || body.contains("overloaded")"#).unwrap();
        assert!(
            scripts
                .should_transfer_response("m", &input_with(500, ""))
                .transfer
        );
        assert!(
            scripts
                .should_transfer("m", &input_with(200, "overloaded"))
                .transfer
        );
        assert!(
            !scripts
                .should_transfer("m", &input_with(200, "ok"))
                .transfer
        );
    }

    #[test]
    fn no_script_means_no_opinion() {
        let scripts = Scripts::default();
        let decision = scripts.should_transfer_response("m", &input_with(500, ""));
        assert!(!decision.transfer);
        assert!(!decision.from_script);
    }

    #[test]
    fn compile_error_is_reported_by_compile() {
        let mut cfg = crate::config::Config::default();
        let mut model = crate::config::MappedModel {
            response_script: Some("this is not rhai ((".into()),
            ..Default::default()
        };
        model.targets.push(crate::config::Target {
            provider: "p".into(),
            model: "m".into(),
            ..crate::config::Target::default()
        });
        cfg.mapped_models.insert("m".into(), model);
        let errors = match Scripts::compile(&cfg) {
            Err(errors) => errors,
            Ok(_) => panic!("expected a compile error"),
        };
        assert_eq!(errors[0].field, "mapped_models.m.response_script");
    }

    #[test]
    fn runtime_error_does_not_transfer_and_reports() {
        let scripts = Scripts::from_source(r#"provider.foo()"#).unwrap();
        let decision = scripts.should_transfer_response("m", &input_with(200, "x"));
        assert!(!decision.transfer);
        assert!(decision.from_script);
        assert!(decision.error.is_some());
    }

    #[test]
    fn request_scripts_are_compiled_separately_from_response_scripts() {
        let mut cfg = crate::config::Config::default();
        let mut model = crate::config::MappedModel {
            request_script: Some(r#"status == 0 && provider == "p""#.into()),
            response_script: Some(r#"status == 500"#.into()),
            ..Default::default()
        };
        model.targets.push(crate::config::Target {
            provider: "p".into(),
            model: "m".into(),
            ..Default::default()
        });
        cfg.mapped_models.insert("m".into(), model);
        let scripts = Scripts::compile(&cfg).unwrap();
        assert!(scripts.has_request_script("m"));
        assert!(scripts.has_response_script("m"));
        let request_input = ScriptInput {
            status: 0,
            provider: "p",
            model: "m",
            first_token_ms: -1,
            ..ScriptInput::default()
        };
        assert!(
            scripts
                .should_transfer_request("m", &request_input)
                .transfer
        );
        assert!(
            scripts
                .should_transfer_response("m", &input_with(500, ""))
                .transfer
        );
    }

    #[test]
    fn request_script_reads_parsed_json_fields() {
        let mut cfg = crate::config::Config::default();
        let mut model = crate::config::MappedModel {
            request_script: Some(
                r#"request["max_tokens"] == 8000 && request["metadata"]["user"] == "vip" && request["messages"][0]["role"] == "user""#
                    .into(),
            ),
            ..Default::default()
        };
        model.targets.push(crate::config::Target {
            provider: "p".into(),
            model: "m".into(),
            ..Default::default()
        });
        cfg.mapped_models.insert("m".into(), model);
        let scripts = Scripts::compile(&cfg).unwrap();
        let body = serde_json::json!({
            "model": "m",
            "max_tokens": 8000,
            "metadata": {"user": "vip"},
            "messages": [{"role": "user", "content": "hi"}]
        });
        let input = ScriptInput {
            status: 0,
            json: Some(&body),
            provider: "p",
            model: "m",
            first_token_ms: -1,
            ..ScriptInput::default()
        };
        assert!(scripts.should_transfer_request("m", &input).transfer);
        let other = serde_json::json!({"max_tokens": 10});
        let input = ScriptInput {
            status: 0,
            json: Some(&other),
            provider: "p",
            model: "m",
            first_token_ms: -1,
            ..ScriptInput::default()
        };
        assert!(!scripts.should_transfer_request("m", &input).transfer);
    }

    #[test]
    fn script_timeout_is_bounded() {
        let scripts = Scripts::from_source("let x = 0; loop { x += 1; }").unwrap();
        let start = Instant::now();
        let decision = scripts.should_transfer_response("m", &input_with(200, ""));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(!decision.transfer);
        assert!(decision.error.is_some());
    }
}
