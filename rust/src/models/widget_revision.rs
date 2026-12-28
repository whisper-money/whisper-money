use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::json;

use crate::enums::WidgetOrigin;
use crate::models::{WidgetDefinition, array_json, model_date};

/// A row of `widget_revisions`: one saved version of a user widget. Going back to an earlier one
/// saves a new revision with its content, noting which one it came from in `restored_from`.
#[model]
pub struct WidgetRevision {
    pub id: Uuid,
    pub widget_definition_id: Uuid,
    pub number: u32,
    #[serde(serialize_with = "array_json::serialize")]
    pub manifest: serde_json::Value,
    pub source: String,
    pub compiled_js: String,
    pub created_via: WidgetOrigin,
    pub restored_from: Option<u32>,
    #[serde(serialize_with = "model_date::serialize")]
    pub created_at: Option<Timestamp>,
    #[serde(serialize_with = "model_date::serialize")]
    pub updated_at: Option<Timestamp>,

    #[belongs_to]
    pub widget_definition: BelongsTo<WidgetDefinition>,
}

impl WidgetRevision {
    /// How many revisions of a widget are kept, the newest ones.
    pub const MAX_KEPT: usize = 50;
}

/// `Database\Factories\WidgetRevisionFactory`: a second revision of a new widget.
#[factory(WidgetRevision)]
pub struct WidgetRevisionFactory;

impl WidgetRevisionFactory {
    fn definition(_: &mut Faker) -> impl IntoCreate<WidgetRevision> {
        let manifest = json!({
            "name": "Widget",
            "size": {"width": "1/2", "height": "m"},
            "data": {"accounts": {"endpoint": "GET /accounts"}},
        });

        create!(WidgetRevision {
            widget_definition: WidgetDefinition::factory(),
            number: 2_u32,
            manifest,
            source: "export default function Widget() { return <span />; }",
            compiled_js: "export default function t(){return null}",
            created_via: WidgetOrigin::Mcp,
        })
    }
}
