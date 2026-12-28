use laravel::auth::{Access, policy};
use laravel::db::{Condition, values};
use laravel::model::{BelongsTo, Faker, HasMany, IntoCreate, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::{Map, Value, json};

use crate::enums::{WidgetFrame, WidgetHeight, WidgetOrigin, WidgetWidth};
use crate::models::concerns::SoftDeletes;
use crate::models::{Dashboard, DashboardPolicy, DashboardWidget, User, WidgetRevision, model_date, array_json};
use crate::services::widgets::state::WidgetStateSchema;

/// A row of `widget_definitions`: a widget the user's agent wrote, a manifest (what data it reads
/// and the sizes it admits) and TSX compiled to the ES module the dashboard loads. Its columns hold
/// the current revision; [`WidgetRevision`] keeps them all.
#[model]
pub struct WidgetDefinition {
    pub id: Uuid,
    pub user_id: Uuid,
    pub name: String,
    /// `{name, size: {width, height, allowed_widths?, allowed_heights?}, frame?, data, state?}`,
    /// kept as read so it serializes back exactly.
    #[serde(serialize_with = "array_json::serialize")]
    pub manifest: Value,
    /// The state keys written so far, each `{value, updated_at}`.
    #[serde(serialize_with = "array_json::serialize_option")]
    pub state: Option<Value>,
    pub source: String,
    pub compiled_js: String,
    pub revision: u32,
    #[serde(serialize_with = "array_json::serialize_option")]
    pub last_error: Option<Value>,
    #[serde(serialize_with = "model_date::serialize")]
    pub last_error_at: Option<Timestamp>,
    pub created_via: WidgetOrigin,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
    #[has_many]
    pub revisions: HasMany<WidgetRevision>,
    /// Where it is placed, on any of the user's dashboards.
    #[has_many]
    pub placements: HasMany<DashboardWidget>,
}

impl WidgetDefinition {
    /// How many widgets a user may keep.
    pub const MAX_PER_USER: usize = 100;

    /// The widgets placed on `dashboard`, each once however many times it is placed:
    /// `scopeOnDashboard`.
    #[must_use]
    pub fn on_dashboard(dashboard: &Dashboard) -> Condition {
        Self::id.is_in(
            DashboardWidget::query()
                .filter(
                    DashboardWidget::dashboard_id.eq(dashboard.id)
                        & DashboardWidget::widget_definition_id.is_not_null(),
                )
                .select_column(DashboardWidget::widget_definition_id),
        )
    }

    /// Every key its manifest declares with its stored value, or its default: `stateValues`.
    #[must_use]
    pub fn state_values(&self) -> Map<String, Value> {
        WidgetStateSchema::of(&self.manifest).values(self.state.as_ref())
    }

    /// Every state key with its value and when it was last written (null while it holds the
    /// default), as the agent and the endpoint answer it: `stateEntries`.
    #[must_use]
    pub fn state_entries(&self) -> Map<String, Value> {
        self.state_values()
            .into_iter()
            .map(|(key, value)| {
                let updated_at = self
                    .state
                    .as_ref()
                    .map_or(Value::Null, |state| state[&key]["updated_at"].clone());
                (key, json!({ "value": value, "updated_at": updated_at }))
            })
            .collect()
    }

    /// The size the manifest places it at by default.
    ///
    /// # Panics
    ///
    /// When the manifest's default size is not a valid one, which the service that saves widgets
    /// never writes.
    #[must_use]
    pub fn default_size(&self) -> (WidgetWidth, WidgetHeight) {
        let size = &self.manifest["size"];
        let width = size["width"].as_str().and_then(WidgetWidth::from_value);
        let height = size["height"].as_str().and_then(WidgetHeight::from_value);

        (
            width.expect("a saved manifest has a valid width"),
            height.expect("a saved manifest has a valid height"),
        )
    }

    /// What the dashboard draws around it: its card unless the manifest says none.
    #[must_use]
    pub fn frame(&self) -> WidgetFrame {
        match self.manifest["frame"].as_str() {
            Some("none") => WidgetFrame::None,
            _ => WidgetFrame::Card,
        }
    }

    /// Whether the manifest admits that size: one of `allowed_widths` (else the default width) and
    /// one of `allowed_heights` (else the default height).
    #[must_use]
    pub fn allows_size(&self, width: WidgetWidth, height: WidgetHeight) -> bool {
        let size = &self.manifest["size"];
        let admits = |allowed: &str, default: &str, value: &str| match size[allowed].as_array() {
            Some(values) => values.iter().any(|allowed| allowed.as_str() == Some(value)),
            None => size[default].as_str() == Some(value),
        };

        admits("allowed_widths", "width", width.as_str()) && admits("allowed_heights", "height", height.as_str())
    }
}

/// A user widget belongs to one user. To anyone else it does not exist, so every check answers 404,
/// never 403. Writing widgets is part of the paid plan, like building dashboards.
pub struct WidgetDefinitionPolicy;

// @parity policy:App\Policies\WidgetDefinitionPolicy
#[policy]
impl WidgetDefinitionPolicy {
    /// Read it and report the errors it raised.
    pub fn view(user: &User, widget: &WidgetDefinition) -> Access {
        Self::owned(user, widget)
    }

    pub async fn create(user: &User) -> laravel::Result<Access> {
        DashboardPolicy::on_plan(user).await
    }

    /// Read its data through the gateway: off the paid plan it is drawn as a placeholder.
    pub async fn read_data(user: &User, widget: &WidgetDefinition) -> laravel::Result<Access> {
        Self::owned_on_plan(user, widget).await
    }

    /// Write the state its manifest declares, only where the widget is drawn at all.
    pub async fn write_state(user: &User, widget: &WidgetDefinition) -> laravel::Result<Access> {
        Self::owned_on_plan(user, widget).await
    }

    /// Save a new revision, or go back to an earlier one.
    pub async fn update(user: &User, widget: &WidgetDefinition) -> laravel::Result<Access> {
        Self::owned_on_plan(user, widget).await
    }
}

impl WidgetDefinitionPolicy {
    fn owned(user: &User, widget: &WidgetDefinition) -> Access {
        if user.id == widget.user_id {
            Access::allow()
        } else {
            Access::deny_as_not_found()
        }
    }

    async fn owned_on_plan(user: &User, widget: &WidgetDefinition) -> laravel::Result<Access> {
        let view = Self::owned(user, widget);
        if !view.allowed() {
            return Ok(view);
        }

        DashboardPolicy::on_plan(user).await
    }
}

/// `Database\Factories\WidgetDefinitionFactory`: a widget as if already saved and compiled, at its
/// first revision, which it creates with it. The module is a stand-in.
///
/// The manifest states rewrite the whole manifest (a column a state can't read), so only the last
/// one applies: to combine changes, make them in one [`WidgetDefinitionFactory::with_manifest`].
#[factory(WidgetDefinition)]
pub struct WidgetDefinitionFactory;

impl WidgetDefinitionFactory {
    const SOURCE: &str = "export default function Widget() { return <div />; }";
    const COMPILED_JS: &str =
        r#"import{jsx as e}from"react/jsx-runtime";function t(){return e("div",{})}export{t as default};"#;

    fn definition(fake: &mut Faker) -> impl IntoCreate<WidgetDefinition> {
        let name = fake.words(2);
        let manifest = Self::default_manifest(&name);
        let first_revision = WidgetRevision::create()
            .number(1_u32)
            .manifest(manifest.clone())
            .source(Self::SOURCE)
            .compiled_js(Self::COMPILED_JS)
            .created_via(WidgetOrigin::Mcp);

        WidgetDefinition::create()
            .user(User::factory())
            .name(name)
            .manifest(manifest)
            .source(Self::SOURCE)
            .compiled_js(Self::COMPILED_JS)
            .revision(1_u32)
            .created_via(WidgetOrigin::Mcp)
            .revisions([first_revision])
    }

    fn default_manifest(name: &str) -> Value {
        json!({
            "name": name,
            "size": {"width": "1/2", "height": "m", "allowed_widths": ["1/2", "1/1"]},
            "data": {"accounts": {"endpoint": "GET /accounts"}},
        })
    }

    /// The default manifest changed by `edit`, in the widget and its first revision.
    #[must_use]
    pub fn with_manifest(self, edit: impl Fn(&mut Value) + Send + Sync + 'static) -> Self {
        self.state(move |widget, fake| {
            let name = fake.words(2);
            let mut manifest = Self::default_manifest(&name);
            edit(&mut manifest);
            widget.name(name).manifest(manifest)
        })
        .after_creating(|widget| async move {
            WidgetRevision::query()
                .filter(WidgetRevision::widget_definition_id.eq(widget.id) & WidgetRevision::number.eq(1))
                .update_values(values! { manifest: widget.manifest })
                .await?;

            Ok(())
        })
    }

    /// Reading `data`: `{key: {endpoint, params?, paginate?}}`.
    #[must_use]
    pub fn reading(self, data: Value) -> Self {
        self.with_manifest(move |manifest| manifest["data"] = data.clone())
    }

    /// Keeping the state `declarations` declare, by key.
    #[must_use]
    pub fn declaring_state(self, declarations: Value) -> Self {
        self.with_manifest(move |manifest| manifest["state"] = declarations.clone())
    }

    /// Drawn without the dashboard's card around it.
    #[must_use]
    pub fn frameless(self) -> Self {
        self.with_manifest(|manifest| manifest["frame"] = json!("none"))
    }

    /// Resizable between the medium height and the height of its content.
    #[must_use]
    pub fn auto_height(self) -> Self {
        self.with_manifest(|manifest| manifest["size"]["allowed_heights"] = json!(["m", "a"]))
    }
}
