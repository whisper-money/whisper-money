use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::enums::{SystemWidget, WidgetHeight, WidgetWidth};
use crate::models::{Dashboard, WidgetDefinition, model_date, array_json};

/// A row of `dashboard_widgets`: one widget placed on a dashboard, where and at what size. Either a
/// system widget (`system_widget`) or one the user's agent wrote (`widget_definition_id`).
#[model]
pub struct DashboardWidget {
    pub id: Uuid,
    pub dashboard_id: Uuid,
    pub system_widget: Option<SystemWidget>,
    pub widget_definition_id: Option<Uuid>,
    #[default]
    pub position: u32,
    pub width: WidgetWidth,
    pub height: WidgetHeight,
    #[serde(serialize_with = "array_json::serialize_option")]
    pub config: Option<serde_json::Value>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub dashboard: BelongsTo<Dashboard>,
    #[belongs_to]
    pub widget_definition: BelongsTo<Option<WidgetDefinition>>,
}

impl DashboardWidget {
    /// Whether the widget it draws admits that size: `sizedWidget()->allowsSize()`. For a user
    /// widget, load [`DashboardWidget::widget_definition`] first: reading it unloaded panics. A row
    /// naming neither kind of widget admits no size.
    #[must_use]
    pub fn allows_size(&self, width: WidgetWidth, height: WidgetHeight) -> bool {
        match self.system_widget {
            Some(widget) => widget.allows_size(width, height),
            None => self
                .widget_definition
                .as_ref()
                .is_some_and(|definition| definition.allows_size(width, height)),
        }
    }
}

/// `Database\Factories\DashboardWidgetFactory`: a random system widget at its default size.
#[factory(DashboardWidget)]
pub struct DashboardWidgetFactory;

impl DashboardWidgetFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<DashboardWidget> {
        let widget = *fake.pick(&SystemWidget::ALL);
        let (width, height) = widget.default_size();

        create!(DashboardWidget {
            dashboard: Dashboard::factory(),
            system_widget: widget,
            width,
            height,
            position: 0_u32,
        })
    }

    /// A system widget at its default size.
    #[must_use]
    pub fn system(self, widget: SystemWidget) -> Self {
        let (width, height) = widget.default_size();
        self.state(move |placement, _| placement.system_widget(widget).width(width).height(height))
    }
}
