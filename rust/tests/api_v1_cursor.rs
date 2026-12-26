//! Cursor pagination of the `/api/v1` lists (`CursorPaginator`), walked through the labels list:
//! newest first, ties on `created_at` broken by the id. Ports `tests/Feature/Api/V1/CursorPaginatorTest.php`,
//! which calls the paginator in process.

use app::models::{Label, PersonalAccessToken, Space, User};
use laravel::model::create;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::{Timestamp, ToSpan};
use serde_json::{Value, json};

struct Fixture {
    user: User,
    bearer: String,
}

impl Fixture {
    async fn new() -> laravel::Result<Self> {
        let user = User::factory().create().await?;
        let (_, plain) = PersonalAccessToken::issue(&user, "api", vec!["api:read".to_owned()], None).await?;

        Ok(Self {
            user,
            bearer: format!("Bearer {plain}"),
        })
    }

    /// Labels with a tie on `created_at` every two rows, returned in the list's order.
    async fn seed(&self, count: i64) -> laravel::Result<Vec<String>> {
        let space = Space::first_where(Space::owner_id.eq(self.user.id) & Space::personal.eq(true))
            .await?
            .unwrap();
        let start: Timestamp = "2026-01-01T00:00:00Z".parse().unwrap();
        for index in 0..count {
            create!(Label::factory() {
                user_id: self.user.id,
                space_id: Some(space.id),
                created_at: start + (index / 2).minutes(),
            })
            .await?;
        }

        let mut labels = Label::query().filter(Label::user_id.eq(self.user.id)).get().await?;
        labels.sort_by_key(|label| std::cmp::Reverse((label.created_at, label.id.to_string())));

        Ok(labels.iter().map(|label| label.id.to_string()).collect())
    }

    async fn page(&self, app: &Application, query: &str) -> TestResponse {
        app.get(format!("/api/v1/labels?{query}"))
            .header("authorization", &self.bearer)
            .await
    }

    async fn ids(&self, app: &Application, query: &str) -> (Vec<String>, bool) {
        let response = self.page(app, query).await;
        response.assert_ok();
        let body: Value = response.json();
        let ids = body["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|label| label["id"].as_str().unwrap().to_owned())
            .collect();

        (ids, body["has_more"].as_bool().unwrap())
    }
}

#[laravel::test]
async fn returns_the_first_page_in_the_fixed_order_25_by_default(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(30).await?;

    assert_eq!(fixture.ids(&app, "").await, (ids[..25].to_vec(), true));

    Ok(())
}

#[laravel::test]
async fn walks_forward_with_starting_after_through_ties_on_the_sort_key(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(7).await?;

    let mut seen = Vec::new();
    let mut query = "limit=2".to_owned();
    loop {
        let (page, has_more) = fixture.ids(&app, &query).await;
        query = format!("limit=2&starting_after={}", page.last().unwrap());
        seen.extend(page);
        if !has_more {
            break;
        }
    }
    assert_eq!(seen, ids);

    Ok(())
}

#[laravel::test]
async fn walks_backward_with_ending_before_through_ties_on_the_sort_key(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(7).await?;

    let mut seen: Vec<String> = Vec::new();
    let mut query = format!("limit=2&ending_before={}", ids.last().unwrap());
    loop {
        let (page, has_more) = fixture.ids(&app, &query).await;
        query = format!("limit=2&ending_before={}", page[0]);
        seen.splice(0..0, page);
        if !has_more {
            break;
        }
    }
    assert_eq!(seen, ids[..ids.len() - 1]);

    Ok(())
}

#[laravel::test]
async fn keeps_each_backward_page_in_the_list_order(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(6).await?;

    assert_eq!(
        fixture.ids(&app, &format!("limit=3&ending_before={}", ids[4])).await,
        (ids[1..4].to_vec(), true)
    );

    Ok(())
}

#[laravel::test]
async fn reports_has_more_only_when_another_object_exists_past_the_page(app: Application) -> laravel::Result<()> {
    for (count, limit, has_more) in [(3, 3, false), (4, 3, true), (2, 3, false)] {
        let fixture = Fixture::new().await?;
        fixture.seed(count).await?;

        assert_eq!(
            fixture.ids(&app, &format!("limit={limit}")).await.1,
            has_more,
            "{count} {limit}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn returns_an_empty_page_after_the_last_object(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(3).await?;

    assert_eq!(
        fixture.ids(&app, &format!("starting_after={}", ids[2])).await,
        (Vec::new(), false)
    );
    assert_eq!(
        fixture.ids(&app, &format!("ending_before={}", ids[0])).await,
        (Vec::new(), false)
    );

    Ok(())
}

#[laravel::test]
async fn returns_an_empty_list_when_there_is_nothing_to_page(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;

    assert_eq!(fixture.ids(&app, "").await, (Vec::new(), false));

    Ok(())
}

#[laravel::test]
async fn accepts_the_limit_bounds_and_rejects_anything_outside_them(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    fixture.seed(2).await?;

    for (limit, message) in [
        ("1", None),
        ("100", None),
        ("0", Some("The limit field must be at least 1.")),
        ("101", Some("The limit field must not be greater than 100.")),
        ("many", Some("The limit field must be an integer.")),
    ] {
        let response = fixture.page(&app, &format!("limit={limit}")).await;
        match message {
            None => {
                response.assert_ok();
            }
            Some(message) => {
                response
                    .assert_status(422)
                    .assert_json_path("errors.limit", json!([message]));
            }
        }
    }

    Ok(())
}

#[laravel::test]
async fn caps_a_page_at_the_limit(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(5).await?;

    assert_eq!(fixture.ids(&app, "limit=1").await, (vec![ids[0].clone()], true));

    Ok(())
}

#[laravel::test]
async fn refuses_both_cursors_at_once(app: Application) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    let ids = fixture.seed(3).await?;

    fixture
        .page(&app, &format!("starting_after={}&ending_before={}", ids[0], ids[2]))
        .await
        .assert_status(422)
        .assert_json_path(
            "errors.starting_after",
            json!(["The starting after field prohibits ending before from being present."]),
        );

    Ok(())
}

#[laravel::test]
async fn answers_400_for_a_cursor_that_does_not_exist_or_lies_outside_the_scoped_query(
    app: Application,
) -> laravel::Result<()> {
    let fixture = Fixture::new().await?;
    fixture.seed(2).await?;
    let someone_elses = Label::factory().create().await?.id.to_string();

    for cursor in ["0196f0a0-0000-7000-8000-000000000000", "abc", someone_elses.as_str()] {
        fixture
            .page(&app, &format!("starting_after={cursor}"))
            .await
            .assert_status(400)
            .assert_exact_json(json!({
                "message": format!("No object with id {cursor} exists in this list."),
                "code": "invalid_cursor",
            }));
    }

    Ok(())
}
