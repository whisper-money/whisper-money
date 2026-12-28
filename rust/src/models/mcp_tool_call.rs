use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::concerns::SoftDeletes;
use crate::models::{User, model_date};

/// A row of `mcp_tool_calls`: one MCP tool a user's agent called. Written once, so no
/// `updated_at`.
#[model]
pub struct McpToolCall {
    pub id: Uuid,
    pub user_id: Uuid,
    pub tool: String,
    #[serde(serialize_with = "model_date::serialize_required")]
    pub created_at: Timestamp,

    #[belongs_to(filter = User::not_deleted())]
    pub user: BelongsTo<User>,
}

/// `Database\Factories\McpToolCallFactory`.
#[factory(McpToolCall)]
pub struct McpToolCallFactory;

impl McpToolCallFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<McpToolCall> {
        let tool = *fake.pick(&["search_transactions", "list_accounts", "get_net_worth"]);

        create!(McpToolCall {
            user: User::factory(),
            tool
        })
    }
}
