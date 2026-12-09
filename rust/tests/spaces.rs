//! `App\Models\Space`, `SpaceInvitation` and the `space_user` memberships.

use app::models::{OWNER_ROLE, Space, SpaceInvitation, User};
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
async fn spaces_serialize_as_the_php_model_does(_app: Application) -> laravel::Result<()> {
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
