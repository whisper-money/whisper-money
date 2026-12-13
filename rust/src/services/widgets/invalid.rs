use laravel::validation::InvalidInput;

/// One reason a widget, or a change to one, was refused: where (`manifest.size.width`,
/// `source:12:5`), what is wrong, and sometimes what to do about it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct WidgetProblem {
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// `App\Services\Widgets\InvalidWidget`: a widget that was not saved, with every reason why in the
/// one shape the agent that wrote it reads. The MCP widget tools hand these to the agent as they are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidWidget {
    pub errors: Vec<WidgetProblem>,
}

impl InvalidWidget {
    /// One reason, at `path`.
    #[must_use]
    pub fn at(path: &str, message: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            errors: vec![WidgetProblem {
                path: path.to_owned(),
                message: message.into(),
                hint: hint.map(str::to_owned),
            }],
        }
    }

    /// The same errors for a web form, under `field`, each with where it is and what to do:
    /// `toValidationException`.
    #[must_use]
    pub fn into_validation(self, field: &str) -> InvalidInput {
        let mut input = InvalidInput::new();
        for error in self.errors {
            let message = format!("{}: {} {}", error.path, error.message, error.hint.unwrap_or_default());
            input.add(field, message.trim().to_owned());
        }

        input
    }
}
