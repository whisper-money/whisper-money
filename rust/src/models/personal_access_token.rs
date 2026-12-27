//! Sanctum's `personal_access_tokens`: `Laravel\Sanctum\PersonalAccessToken`, with the app's
//! prefixed plaintext (`App\Models\Concerns\HasPrefixedApiTokens`).

use laravel::db::Condition;
use laravel::model::{create, model, update};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use subtle::ConstantTimeEq;

use crate::enums::AccessTokenType;
use crate::models::User;
use crate::models::concerns::SoftDeletes;

/// The `tokenable_type` of a user's token: the PHP model's class, as there is no morph map.
pub const USER_MORPH_CLASS: &str = r"App\Models\User";

/// A row of `personal_access_tokens`: a token's SHA-256 hash, never its plaintext, with the
/// abilities it carries and when it expires.
#[model]
pub struct PersonalAccessToken {
    pub id: u64,
    pub tokenable_type: String,
    pub tokenable_id: Uuid,
    pub name: String,
    #[serde(skip)]
    pub token: String,
    /// Sanctum's `json` cast over a `text` column: a list of ability names, or null.
    pub abilities: Option<serde_json::Value>,
    pub last_used_at: Option<Timestamp>,
    pub expires_at: Option<Timestamp>,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl PersonalAccessToken {
    /// The tokens issued to the user, expired ones included: `$user->tokens()`.
    #[must_use]
    pub fn held_by(user: &User) -> Condition {
        Self::tokenable_id.eq(user.id) & Self::tokenable_type.eq(USER_MORPH_CLASS)
    }

    /// `HasPrefixedApiTokens::createToken`: issues a token `<prefix><40 random chars><crc32b>`
    /// and stores its hash. Returns the row and the plaintext, which is never readable again.
    ///
    /// # Errors
    ///
    /// Fails when the abilities span both surfaces, or the row can't be written.
    pub async fn issue(
        user: &User,
        name: &str,
        abilities: Vec<String>,
        expires_at: Option<Timestamp>,
    ) -> laravel::Result<(Self, String)> {
        let prefix = AccessTokenType::from_abilities(&abilities)?
            .map_or_else(|| AccessTokenType::GENERIC_PREFIX.to_owned(), AccessTokenType::prefix);
        let entropy = laravel::str::random(40);
        let plain = format!("{prefix}{entropy}{:08x}", crc32fast::hash(entropy.as_bytes()));

        let token = create!(Self {
            tokenable_type: USER_MORPH_CLASS,
            tokenable_id: user.id,
            name: name,
            token: crate::support::sha256(&plain),
            abilities: Some(serde_json::json!(abilities)),
            expires_at: expires_at,
        })
        .await?;

        Ok((token, plain))
    }

    /// `PersonalAccessToken::findToken`: a legacy `<id>|<secret>` token by its id and the hash of
    /// its secret, any other by the hash of the whole string.
    ///
    /// # Errors
    ///
    /// Fails when the token can't be read.
    pub async fn find_token(plain: &str) -> laravel::Result<Option<Self>> {
        let Some((id, secret)) = plain.split_once('|') else {
            return Self::first_where(Self::token.eq(crate::support::sha256(plain))).await;
        };
        let Ok(id) = id.parse::<u64>() else {
            return Ok(None);
        };

        let token = Self::find(id).await?;

        Ok(token.filter(|token| bool::from(token.token.as_bytes().ct_eq(crate::support::sha256(secret).as_bytes()))))
    }

    /// The token's abilities, empty when the column is null.
    #[must_use]
    pub fn ability_list(&self) -> Vec<String> {
        self.abilities
            .as_ref()
            .and_then(|abilities| serde_json::from_value(abilities.clone()).ok())
            .unwrap_or_default()
    }

    #[must_use]
    pub fn has_ability(&self, ability: &str) -> bool {
        self.ability_list().iter().any(|held| held == ability)
    }

    /// Sanctum's `can()`: the ability itself, or the `*` wildcard, which grants every ability.
    #[must_use]
    pub fn can(&self, ability: &str) -> bool {
        self.ability_list().iter().any(|held| held == ability || held == "*")
    }

    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.expires_at
            .is_some_and(|expires_at| expires_at < laravel::now().timestamp())
    }

    /// The user the token belongs to, unless they deleted their account.
    ///
    /// # Errors
    ///
    /// Fails when the user can't be read.
    pub async fn owner(&self) -> laravel::Result<Option<User>> {
        if self.tokenable_type != USER_MORPH_CLASS {
            return Ok(None);
        }

        User::first_where(User::id.eq(self.tokenable_id) & User::not_deleted()).await
    }

    /// Sanctum's `last_used_at` stamp, saved through the model so `updated_at` moves too.
    ///
    /// # Errors
    ///
    /// Fails when the row can't be written.
    pub async fn touch_last_used(&mut self) -> laravel::Result<()> {
        let now = laravel::now().timestamp();

        update!(self {
            last_used_at: Some(now)
        })
        .await?;

        Ok(())
    }
}
