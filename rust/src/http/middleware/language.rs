use laravel::http::{Next, middleware};
use laravel::model::update;
use laravel::prelude::*;

use crate::http::current_user;
use crate::locale::{self, DEFAULT_LANGUAGE};
use crate::models::User;

const LANGUAGE: &str = "language";

#[laravel::query]
struct LanguageOverride {
    lang: Option<String>,
}

/// Settles the language the request is translated into, and pins the region the browser asks for
/// onto a user who has none yet: `App\Http\Middleware\SetLocale`.
///
/// The writes are quiet: nothing listens for a user's updates, and a request shouldn't announce
/// one to a test's event fake.
#[middleware]
pub async fn set_locale(mut request: Request, next: Next) -> laravel::Result<Response> {
    let mut user = current_user(&request).await?;
    let language = language_for(&request, user.as_mut()).await?;

    if let Some(user) = user.as_mut().filter(|user| user.format_locale.is_none()) {
        let format_locale = locale::format_locale_from_header(
            request.header("accept-language"),
            Some(user.locale.as_deref().unwrap_or(&language)),
        );
        update!(user {
            format_locale: Some(format_locale)
        })
        .quietly()
        .await?;
    }

    if let Some(user) = user {
        request.extensions_mut().insert(user);
    }
    laravel::context::add_hidden(LANGUAGE, language);

    Ok(next.run(request).await)
}

/// Translates the rest of the request into `language`.
pub(super) fn set_current_language(language: &str) {
    laravel::context::add_hidden(LANGUAGE, language.to_owned());
}

/// The language the request is translated into: two letters, one of [`locale::LANGUAGES`].
pub fn current_language() -> String {
    laravel::context::get_hidden(LANGUAGE).unwrap_or_else(|| DEFAULT_LANGUAGE.to_owned())
}

/// A `?lang=` the app is translated into wins and is remembered; then the user's own language,
/// detected and saved the first time; then the guest's session; then the browser's header.
async fn language_for(request: &Request, user: Option<&mut User>) -> laravel::Result<String> {
    let session = request.session()?;
    let LanguageOverride { lang } = request.query().await?;

    if let Some(lang) = lang.filter(|lang| locale::is_language(lang)) {
        session.put("locale", &lang);

        return Ok(lang);
    }

    if let Some(user) = user {
        if let Some(language) = &user.locale {
            return Ok(language.clone());
        }

        let detected = session
            .get::<String>("locale")
            .filter(|language| locale::is_language(language))
            .unwrap_or_else(|| locale::language_from_header(request.header("accept-language")).to_owned());
        update!(user {
            locale: Some(detected.clone())
        })
        .quietly()
        .await?;

        return Ok(detected);
    }

    if let Some(language) = session.get::<String>("locale") {
        return Ok(language);
    }

    let detected = locale::language_from_header(request.header("accept-language")).to_owned();
    session.put("locale", &detected);

    Ok(detected)
}
