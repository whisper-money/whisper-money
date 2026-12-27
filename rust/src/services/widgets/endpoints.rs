//! `App\Services\Widgets\Gateway\EndpointRegistry`: the `GET /api/v1` endpoints a widget may read,
//! the allow list of the widget data gateway. What a manifest's data call is checked against: the
//! endpoint's name, whether it is a cursor-paginated list, and every parameter it takes, with
//! whether it is a list or a single value (`Endpoint::parameters()`: its path parameters, `space`
//! when it is scoped to a space, the cursor ones when it is a list, then its form request's).
//!
//! Only the metadata: reading the endpoints is the data gateway's.

/// Whether a parameter takes a list (`label_ids`) or a single value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParameterKind {
    Value,
    List,
}

/// One endpoint a widget may read.
#[derive(Debug)]
pub struct Endpoint {
    /// How a manifest names it: `GET /accounts/{account}/balances`.
    pub name: &'static str,
    /// A cursor-paginated list, which `paginate: "all"` can read whole.
    pub listable: bool,
    /// Every parameter it takes, in the order PHP lists them.
    pub parameters: &'static [(&'static str, ParameterKind)],
}

/// The cursor parameters every list endpoint takes.
pub const CURSOR_PARAMETERS: [&str; 3] = ["limit", "starting_after", "ending_before"];

/// Every registered endpoint, in the registry's order.
pub const ENDPOINTS: &[Endpoint] = &[
    Endpoint {
        name: "GET /spaces",
        listable: false,
        parameters: &[],
    },
    Endpoint {
        name: "GET /accounts",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /accounts/{account}",
        listable: false,
        parameters: &[("account", ParameterKind::Value), ("space", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /accounts/{account}/balances",
        listable: true,
        parameters: &[
            ("account", ParameterKind::Value),
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /transactions",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
            ("query", ParameterKind::Value),
            ("account_id", ParameterKind::Value),
            ("category_id", ParameterKind::Value),
            ("label_ids", ParameterKind::List),
            ("from", ParameterKind::Value),
            ("to", ParameterKind::Value),
            ("min_amount", ParameterKind::Value),
            ("max_amount", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /transactions/{transaction}",
        listable: false,
        parameters: &[("transaction", ParameterKind::Value), ("space", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /categories",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /categories/{category}",
        listable: false,
        parameters: &[("category", ParameterKind::Value), ("space", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /labels",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /labels/{label}",
        listable: false,
        parameters: &[("label", ParameterKind::Value), ("space", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /automation-rules",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /automation-rules/{automation_rule}",
        listable: false,
        parameters: &[
            ("automation_rule", ParameterKind::Value),
            ("space", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /budgets",
        listable: true,
        parameters: &[
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /budgets/{budget}",
        listable: false,
        parameters: &[("budget", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /savings-goals",
        listable: true,
        parameters: &[
            ("space", ParameterKind::Value),
            ("limit", ParameterKind::Value),
            ("starting_after", ParameterKind::Value),
            ("ending_before", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /savings-goals/{savings_goal}",
        listable: false,
        parameters: &[("savings_goal", ParameterKind::Value), ("space", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /achievements",
        listable: false,
        parameters: &[],
    },
    Endpoint {
        name: "GET /analytics/cashflow",
        listable: false,
        parameters: &[("from", ParameterKind::Value), ("to", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /analytics/net-worth",
        listable: false,
        parameters: &[
            ("from", ParameterKind::Value),
            ("to", ParameterKind::Value),
            ("granularity", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /analytics/spending-by-category",
        listable: false,
        parameters: &[
            ("from", ParameterKind::Value),
            ("to", ParameterKind::Value),
            ("parent_category_id", ParameterKind::Value),
        ],
    },
    Endpoint {
        name: "GET /analytics/spending-by-label",
        listable: false,
        parameters: &[("from", ParameterKind::Value), ("to", ParameterKind::Value)],
    },
    Endpoint {
        name: "GET /analytics/credit-card-usage",
        listable: false,
        parameters: &[],
    },
    Endpoint {
        name: "GET /analytics/monthly-savings",
        listable: false,
        parameters: &[],
    },
    Endpoint {
        name: "GET /analytics/aggregate",
        listable: false,
        parameters: &[
            ("space", ParameterKind::Value),
            ("group_by", ParameterKind::List),
            ("metrics", ParameterKind::List),
            ("from", ParameterKind::Value),
            ("to", ParameterKind::Value),
            ("category_ids", ParameterKind::List),
            ("include_subcategories", ParameterKind::Value),
            ("label_ids", ParameterKind::List),
            ("account_ids", ParameterKind::List),
            ("types", ParameterKind::List),
            ("query", ParameterKind::Value),
        ],
    },
];

/// The endpoint a manifest names, `GET /path`.
#[must_use]
pub fn find(name: &str) -> Option<&'static Endpoint> {
    ENDPOINTS.iter().find(|endpoint| endpoint.name == name)
}

impl Endpoint {
    /// The parameters in braces in its path.
    pub fn path_parameters(&self) -> impl Iterator<Item = &'static str> {
        self.name
            .split('/')
            .filter_map(|segment| segment.strip_prefix('{').and_then(|segment| segment.strip_suffix('}')))
    }

    /// The kind of parameter `name` is, if it takes one by that name.
    #[must_use]
    pub fn parameter(&self, name: &str) -> Option<ParameterKind> {
        self.parameters
            .iter()
            .find_map(|(parameter, kind)| (*parameter == name).then_some(*kind))
    }
}
