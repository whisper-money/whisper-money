//! `App\Models\Space`, `SpaceInvitation` and the `space_user` memberships.

use app::models::{Category, OWNER_ROLE, Space, SpaceInvitation, User};
use app::space_resolver;
use laravel::model::create;
use laravel::testing::prelude::*;

#[laravel::test]
async fn spaces_count_the_owner_and_members_and_nobody_else(_app: Application) -> laravel::Result<()> {
    let space = Space::factory().create().await?;
    let owner = User::find(space.owner_id).await?.unwrap();
    let member = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    space.add_member(&member, "viewer").await?;

    assert!(space.has_member(&owner).await?);
    assert!(space.has_member(&member).await?);
    assert!(!space.has_member(&stranger).await?);

    assert_eq!(space.role_for(&owner).await?.as_deref(), Some(OWNER_ROLE));
    assert_eq!(space.role_for(&member).await?.as_deref(), Some("viewer"));
    assert_eq!(space.role_for(&stranger).await?, None);

    Ok(())
}

#[laravel::test]
async fn spaces_serialize_as_the_frontend_reads_them(_app: Application) -> laravel::Result<()> {
    let created = Space::factory().personal().create().await?;
    let space = Space::find(created.id).await?.unwrap();
    let json = serde_json::to_value(&space)?;

    let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(keys, ["id", "owner_id", "name", "personal", "created_at", "updated_at"]);
    assert_eq!(json["personal"], true);
    assert_eq!(json["name"], "Personal");

    Ok(())
}

#[laravel::test]
async fn space_invitations_expire_and_get_accepted(_app: Application) -> laravel::Result<()> {
    let pending = SpaceInvitation::factory().create().await?;
    let expired = SpaceInvitation::factory().expired().create().await?;
    let accepted = SpaceInvitation::factory().accepted().create().await?;
    let open_ended = create!(SpaceInvitation::factory() { expires_at: None::<laravel::time::Timestamp> }).await?;

    assert!(!pending.is_expired() && !pending.is_accepted());
    assert!(expired.is_expired());
    assert!(accepted.is_accepted());
    assert!(!open_ended.is_expired());
    assert_eq!(pending.role, "member");

    Ok(())
}

#[laravel::test]
async fn the_space_resolver_picks_an_accessible_space_or_the_personal_one(_app: Application) -> laravel::Result<()> {
    let mut user = User::factory().create().await?;
    let shared = Space::factory().create().await?;
    shared.add_member(&user, "member").await?;
    let strangers = Space::factory().create().await?;

    let personal = space_resolver::for_api_request(&mut user, None).await?;
    assert!(personal.personal && personal.owner_id == user.id);

    let picked = space_resolver::for_api_request(&mut user, Some(&shared.id.to_string())).await?;
    assert_eq!(picked.id, shared.id);

    let refusal = space_resolver::for_api_request(&mut user, Some(&strangers.id.to_string()))
        .await
        .unwrap_err();
    assert_eq!(refusal.status(), 422);
    assert!(refusal.to_string().contains(&format!(
        "You do not have access to a space with id {}. List the valid ids with GET /api/v1/spaces.",
        strangers.id
    )));

    Ok(())
}

#[laravel::test]
async fn the_space_resolver_leaves_another_members_rows_out(_app: Application) -> laravel::Result<()> {
    let space = Space::factory().create().await?;
    let owner = User::find(space.owner_id).await?.unwrap();
    let member = User::factory().create().await?;
    space.add_member(&member, "member").await?;
    let mine = create!(Category::factory() { user_id: member.id, space_id: space.id }).await?;
    create!(Category::factory() { user_id: owner.id, space_id: space.id }).await?;

    let visible = Category::query()
        .filter(space_resolver::owned_in_space::<Category>(&member, &space))
        .pluck(Category::id)
        .await?;

    assert_eq!(visible, [mine.id]);

    Ok(())
}
