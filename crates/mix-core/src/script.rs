//! Rhai scripts that decide whether a response should trigger failover.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use rhai::{Dynamic, Engine, Scope, AST};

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
    pub headers: &'a [(String, String)],
    pub provider: &'a str,
    pub model: &'a str,
    pub attempt: u32,
    pub first_token_ms: i64,
}

const MAX_OPERATIONS: u64 = 100_000;
const MAX_DURATION: Duration = Duration::from_millis(10);

/// Compiled scripts: one per mapped model plus the global default.
#[derive(Default)]
pub struct Scripts {
    compiled: BTreeMap<String, AST>,
    default: Option<AST>,
}

impl Scripts {
    pub fn compile(cfg: &crate::config::Config) -> Result<Scripts, Vec<ValidationError>> {
        let mut errors = Vec::new();
        let engine = engine();
        let default = cfg.failover.default_script.as_ref().and_then(|source| {
            match engine.compile(source) {
                Ok(ast) => Some(ast),
                Err(error) => {
                    errors.push(ValidationError::new("failover.default_script", error.to_string()));
                    None
                }
            }
        });
        let mut compiled = BTreeMap::new();
        for (name, model) in &cfg.mapped_models {
            let Some(source) = &model.failover_script else {
                continue;
            };
            match engine.compile(source) {
                Ok(ast) => {
                    compiled.insert(name.clone(), ast);
                }
                Err(error) => errors.push(ValidationError::new(
                    format!("mapped_models.{name}.failover_script"),
                    error.to_string(),
                )),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        Ok(Scripts { compiled, default })
    }

    pub fn from_source(source: &str) -> Result<Scripts, String> {
        let ast = engine().compile(source).map_err(|e| e.to_string())?;
        Ok(Scripts {
            compiled: BTreeMap::new(),
            default: Some(ast),
        })
    }

    pub fn has_script(&self, mapped_model: &str) -> bool {
        self.compiled.contains_key(mapped_model) || self.default.is_some()
    }

    /// Run the model's script (or the default). No script → no opinion.
    pub fn should_transfer(&self, mapped_model: &str, input: &ScriptInput<'_>) -> ScriptDecision {
        let Some(ast) = self.compiled.get(mapped_model).or(self.default.as_ref()) else {
            return ScriptDecision::default();
        };
        let engine = engine();
        let mut scope = Scope::new();
        scope.push_constant("status", i64::from(input.status));
        scope.push_constant("error_message", input.error_message.to_string());
        scope.push_constant("body", truncate(input.body, 256 * 1024));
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
        let scripts = Scripts::from_source(r#"status == 500 || body.contains("overloaded")"#).unwrap();
        assert!(scripts.should_transfer("m", &input_with(500, "")).transfer);
        assert!(scripts.should_transfer("m", &input_with(200, "overloaded")).transfer);
        assert!(!scripts.should_transfer("m", &input_with(200, "ok")).transfer);
    }

    #[test]
    fn no_script_means_no_opinion() {
        let scripts = Scripts::default();
        let decision = scripts.should_transfer("m", &input_with(500, ""));
        assert!(!decision.transfer);
        assert!(!decision.from_script);
    }

    #[test]
    fn compile_error_is_reported_by_compile() {
        let mut cfg = crate::config::Config::default();
        let mut model = crate::config::MappedModel {
            failover_script: Some("this is not rhai ((".into()),
            ..Default::default()
        };
        model.responses.push(crate::config::Target {
            provider: "p".into(),
            model: "m".into(),
        });
        cfg.mapped_models.insert("m".into(), model);
        let errors = match Scripts::compile(&cfg) {
            Err(errors) => errors,
            Ok(_) => panic!("expected a compile error"),
        };
        assert_eq!(errors[0].field, "mapped_models.m.failover_script");
    }

    #[test]
    fn runtime_error_does_not_transfer_and_reports() {
        let scripts = Scripts::from_source(r#"provider.foo()"#).unwrap();
        let decision = scripts.should_transfer("m", &input_with(200, "x"));
        assert!(!decision.transfer);
        assert!(decision.from_script);
        assert!(decision.error.is_some());
    }

    #[test]
    fn script_timeout_is_bounded() {
        let scripts = Scripts::from_source("let x = 0; loop { x += 1; }").unwrap();
        let start = Instant::now();
        let decision = scripts.should_transfer("m", &input_with(200, ""));
        assert!(start.elapsed() < Duration::from_secs(1));
        assert!(!decision.transfer);
        assert!(decision.error.is_some());
    }
}
