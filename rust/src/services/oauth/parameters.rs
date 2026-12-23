//! The parameters of an OAuth request, read as League's grants read them.

use indexmap::IndexMap;
use laravel::prelude::*;
use serde_json::Value;

use super::refusal::Refusal;
use crate::http::handlers::api_v1::input::parse_query;
use crate::support::php_str::trim;

pub struct Parameters(IndexMap<String, Value>);

impl Parameters {
    #[must_use]
    pub fn of_query(request: &Request) -> Self {
        Self(parse_query(request.uri().query().unwrap_or_default()))
    }

    /// The body's alone: a code or a secret in the URL would end up in logs, so it isn't read there.
    ///
    /// # Errors
    ///
    /// Fails when the body can't be read.
    pub async fn of_body(request: &mut Request) -> laravel::Result<Self> {
        request.load_input().await?;

        Ok(Self(request.parse().unwrap_or_default()))
    }

    /// `getRequestParameter()`: the value trimmed, or none when it is missing or blank.
    ///
    /// # Errors
    ///
    /// Refuses one sent as a list.
    pub fn get(&self, name: &str) -> Result<Option<String>, Refusal> {
        let value = match self.0.get(name) {
            None | Some(Value::Null | Value::Bool(false)) => return Ok(None),
            Some(Value::Bool(true)) => "1".to_owned(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::String(text)) => trim(text).to_owned(),
            Some(Value::Array(_) | Value::Object(_)) => return Err(Refusal::invalid_parameter(name)),
        };

        Ok((!value.is_empty()).then_some(value))
    }

    /// # Errors
    ///
    /// Refuses a request without the parameter.
    pub fn require(&self, name: &str) -> Result<String, Refusal> {
        self.get(name)?.ok_or_else(|| Refusal::invalid_parameter(name))
    }
}
