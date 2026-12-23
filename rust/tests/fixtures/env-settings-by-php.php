<?php

/*
 * What PHP's config files make of random environments, for `env_settings_parity.rs`: each case
 * sets a random raw value (blank, `null`, `(true)`, `off`, quoted, numeric junk…) for some of
 * the variables the settings Rust ports read, or leaves them unset, re-reads `config/*.php` and
 * records every ported setting as the app consumes it: all of them with nothing set, and for each
 * case the ones that differ from that. Regenerate from the repository root:
 *
 *     APP_ENV=testing php rust/tests/fixtures/env-settings-by-php.php \
 *         > rust/tests/fixtures/env-settings-by-php.json
 */

use App\Models\User;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Env;
use Sentry\Dsn;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

mt_srand(20261223);

$variables = [
    'APP_NAME', 'APP_URL', 'ASSET_URL', 'ADMIN_EMAIL',
    'DEMO_ENABLED', 'DEMO_EMAIL', 'DEMO_PASSWORD', 'PRESS_EMAIL', 'PRESS_PASSWORD', 'REVIEW_EMAIL', 'REVIEW_PASSWORD',
    'ACHIEVEMENTS_STREAKS_FROM', 'ACHIEVEMENTS_RATES_FROM', 'ACHIEVEMENTS_RARITY_FLOOR',
    'AI_PROVIDER',
    'AI_CATEGORIZATION_ENABLED', 'AI_CATEGORIZATION_PROVIDER', 'AI_CATEGORIZATION_MODEL', 'AI_CATEGORIZATION_JEV_RATIO',
    'AI_CATEGORIZATION_JEV_UNAMBIGUOUS_THRESHOLD', 'AI_CATEGORIZATION_LABEL_CONFIDENCE', 'AI_CATEGORIZATION_RULE_CONFIDENCE',
    'AI_CATEGORIZATION_RECURRING_KIND_CONFIDENCE', 'AI_CATEGORIZATION_GROUP_BATCH_SIZE', 'AI_CATEGORIZATION_QUEUE',
    'AI_CATEGORIZATION_RETRY_DELAY', 'AI_CATEGORIZATION_UPSELL_SAMPLE_RATE',
    'AI_SUGGESTIONS_PROVIDER', 'AI_SUGGESTIONS_MODEL', 'AI_SUGGESTIONS_MIN_GROUP_COUNT', 'AI_SUGGESTIONS_MAX_GROUPS',
    'AI_SUGGESTIONS_GROUP_BATCH_SIZE', 'AI_SUGGESTIONS_NOISE_FRACTION', 'AI_SUGGESTIONS_CONFIDENCE_FLOOR',
    'AI_SUGGESTIONS_AUTO_SELECT', 'AI_SUGGESTIONS_OVERBROAD_FRACTION', 'AI_SUGGESTIONS_MIN_MATCH_COUNT',
    'AI_SUGGESTIONS_MIN_TRANSACTIONS', 'AI_SUGGESTIONS_THROTTLE_DAYS', 'AI_SUGGESTIONS_CONSENT_VERSION',
    'AI_SUGGESTIONS_REPORT_WEEKS', 'AI_SUGGESTIONS_REPORT_EXCLUDED_EMAILS',
    'AI_REPORTS_PROVIDER', 'AI_REPORTS_MODEL', 'AI_REPORTS_TIMEOUT',
    'GEMINI_API_KEY', 'GEMINI_URL', 'OLLAMA_API_KEY', 'OLLAMA_URL', 'OPENAI_COMPATIBLE_URL', 'OPENAI_COMPATIBLE_API_KEY',
    'TYPESAFE_API_KEY', 'TYPESAFE_MODEL', 'TYPESAFE_CONCURRENCY',
    'AI_IMPORT_MAPPING_ENABLED', 'AI_IMPORT_MAPPING_FREE_USERS_ENABLED', 'AI_IMPORT_MAPPING_MIN_CONFIDENCE',
    'AI_IMPORT_MAPPING_ATTEMPTS', 'AI_IMPORT_MAPPING_TIMEOUT_SECONDS', 'AI_IMPORT_MAPPING_REPORT_EVERY_MINUTES',
    'AI_IMPORT_MAPPING_CACHE_TTL_DAYS',
    'AI_MONTHLY_SUMMARY_ENABLED', 'AI_MONTHLY_SUMMARY_PROVIDER', 'AI_MONTHLY_SUMMARY_MODEL', 'AI_MONTHLY_SUMMARY_TIMEOUT',
    'AI_MONTHLY_SUMMARY_ATTEMPTS', 'AI_MONTHLY_SUMMARY_MAX_LENGTH',
    'FULL_IMPORT_ENABLED',
    'MONTHLY_SUMMARY_FIRST_DAY', 'MONTHLY_SUMMARY_LAST_DAY', 'MONTHLY_SUMMARY_SEND_HOUR',
    'MONTHLY_SUMMARY_FALLBACK_TIMEZONE', 'MONTHLY_SUMMARY_NODE_BINARY',
    'WIDGET_GATEWAY_CALLS_PER_MINUTE', 'WIDGET_GATEWAY_MAX_ROWS', 'WIDGET_ERRORS_PER_MINUTE', 'WIDGETS_BUN_BINARY',
    'WIDGETS_COMPILE_TIMEOUT', 'WIDGETS_RENDER_TIMEOUT', 'WIDGETS_RENDER_CONCURRENCY',
    'MAIL_FROM_ADDRESS', 'MAIL_FROM_NAME', 'MAIL_DRIP_FROM_ADDRESS', 'MAIL_DRIP_FROM_NAME', 'DRIP_EMAILS_ENABLED',
    'REPORT_RECIPIENTS', 'EMAIL_VERIFICATION_ENABLED', 'REGISTRATION_ENABLED', 'AUTH_PASSWORD_TIMEOUT',
    'MAIL_NEWSLETTER_HI_ADDRESS', 'MAIL_NEWSLETTER_HI_NAME', 'MAIL_NEWSLETTER_NO_REPLY_ADDRESS',
    'MAIL_NEWSLETTER_NO_REPLY_NAME', 'MAIL_NEWSLETTER_VICTOR_ADDRESS', 'MAIL_NEWSLETTER_VICTOR_NAME',
    'MAIL_NEWSLETTER_ALVARO_ADDRESS', 'MAIL_NEWSLETTER_ALVARO_NAME',
    'ENABLEBANKING_APP_ID', 'ENABLEBANKING_PRIVATE_KEY_PATH', 'ENABLEBANKING_REDIRECT_URL',
    'AWS_SES_TOPIC_ARN', 'DISCORD_WEBHOOK_URL', 'DISCORD_AI_COHORT_WEBHOOK_URL', 'OPENAI_APPS_CHALLENGE', 'RESEND_API_KEY',
    'SESSION_DOMAIN', 'SESSION_SECURE_COOKIE', 'SESSION_SAME_SITE',
    'SUBSCRIPTIONS_ENABLED', 'SUBSCRIPTION_LATAM_PRICING', 'SUBSCRIPTIONS_DEFAULT_PLAN', 'PROMO_ENABLED',
    'SUBSCRIPTION_SECOND_OFFER', 'STRIPE_SECOND_OFFER_COUPON_ID', 'STRIPE_RETENTION_COUPON_ID',
    'SUBSCRIPTIONS_FREE_PLAN_ESCAPE_DELAY_HOURS', 'STRIPE_TAX_RATES', 'STRIPE_PRO_PRODUCT_ID',
    'CASHIER_CURRENCY', 'CASHIER_CURRENCY_LOCALE', 'STRIPE_KEY', 'STRIPE_SECRET', 'STRIPE_WEBHOOK_SECRET',
    'STRIPE_WEBHOOK_TOLERANCE',
    'PASSPORT_PUBLIC_KEY', 'PASSPORT_PRIVATE_KEY', 'MCP_AUTHORIZATION_SERVER', 'TRUSTED_PROXIES',
    'APP_ENV', 'SENTRY_LARAVEL_DSN', 'SENTRY_DSN', 'SENTRY_RELEASE', 'SENTRY_ENVIRONMENT', 'SENTRY_SAMPLE_RATE',
    'SENTRY_TRACES_SAMPLE_RATE', 'SENTRY_ENABLE_LOGS',
    'MAIL_MAILER', 'MAIL_SCHEME', 'MAIL_HOST', 'MAIL_PORT', 'MAIL_USERNAME', 'MAIL_PASSWORD', 'MAIL_EHLO_DOMAIN',
    'AWS_DEFAULT_REGION', 'AWS_ACCESS_KEY_ID', 'AWS_SECRET_ACCESS_KEY', 'AWS_SESSION_TOKEN',
];

$raw = [
    '', ' ', 'null', 'NULL', '(null)', 'empty', '(Empty)', 'true', 'TRUE', '(true)', 'false', '(false)',
    '0', '1', '-3', '2', '7', '12', '40', '0.25', '3.5', '-0.5', '.75', '1e2', '12abc', 'abc', ' 7', '7 ',
    'on', 'off', 'yes', 'no', '"true"', '"null"', "'single'", '"quoted value"', '""', "''", '"a',
    'gemini', 'ollama', 'lax', 'Strict', 'none', 'NONE', 'example.com', 'https://whisper.test/', 'https://whisper.test',
    'a@b.test', ' A@B.test , c@d.test,,0, ', 'x@y.test,', 'Europe/Lisbon', 'Name With Spaces', 'Álvaro',
    'production', 'staging', 'https://public@sentry.invalid/1', 'monthly', ' Monthly ', 'txr_1, txr_2,,0', 'usd',
    'smtp', 'log', 'ses', '10.0.0.1, 10.0.0.2', '465', '70000',
];

$pick = fn (array $from): mixed => $from[mt_rand(0, count($from) - 1)];

$set = function (string $name, ?string $value): void {
    if ($value === null) {
        unset($_SERVER[$name], $_ENV[$name]);
        putenv($name);

        return;
    }

    $_SERVER[$name] = $_ENV[$name] = $value;
    putenv("{$name}={$value}");
};

$read = function (): array {
    $configs = [];
    foreach (['app', 'auth', 'mail', 'services', 'session', 'achievements', 'ai_categorization', 'ai_suggestions',
        'ai_reports', 'ai_import_mapping', 'ai_monthly_summary', 'full_import', 'monthly_summary', 'widgets',
        'subscriptions', 'cashier', 'passport', 'mcp', 'sentry'] as $file) {
        $configs[$file] = require config_path("{$file}.php");
    }
    $configs['ai'] = require base_path('vendor/laravel/ai/config/ai.php');
    $configs['framework_app'] = require base_path('vendor/laravel/framework/config/app.php');
    // `bootstrap/app.php`'s.
    $trustedProxies = env('TRUSTED_PROXIES');
    $configs['proxies'] = is_string($trustedProxies) ? array_map('trim', explode(',', $trustedProxies)) : '*';

    return $configs;
};

$text = fn (mixed $value): string => (string) $value;
$nullable = fn (mixed $value): ?string => $value === null ? null : (string) $value;
// What a consumer that tests the value for its truth (`if (config(…))`, `?:`) is left with.
$truthy = fn (mixed $value): ?string => $value ? (string) $value : null;
// Sentry's `Dsn`. The SDK refuses to start on one it can't parse, and so does Rust (in production),
// which the cross-check reads as no DSN.
$dsn = function (mixed $value): ?string {
    try {
        return $value ? (string) Dsn::createFromString((string) $value) : null;
    } catch (Throwable) {
        return null;
    }
};
// `MailManager::addSesCredentials()`.
$sesCredentials = fn (array $ses): ?array => ! empty($ses['key']) && ! empty($ses['secret'])
    ? ['key' => (string) $ses['key'], 'secret' => (string) $ses['secret'], 'token' => empty($ses['token']) ? null : (string) $ses['token']]
    : null;

$settings = function (array $c) use ($text, $nullable, $truthy, $dsn, $sesCredentials): array {
    config(['app.admin_email' => $c['app']['admin_email']]);
    $cat = $c['ai_categorization'];
    $sug = $c['ai_suggestions'];
    $providers = $c['ai']['providers'];
    $sameSite = $c['session']['same_site'];

    return [
        'app.name' => $text($c['app']['name']),
        // The framework keeps the address without its trailing slash, as `url()` builds on it.
        'app.url' => rtrim($text($c['app']['url']), '/'),
        'app.asset_url' => $text($c['framework_app']['asset_url']),
        'app.admin_email' => User::adminEmails(),
        'app.demo.enabled' => (bool) $c['app']['demo']['enabled'],
        'app.demo.email' => $text($c['app']['demo']['email']),
        'app.demo.password' => $text($c['app']['demo']['password']),
        'app.press.email' => $text($c['app']['press']['email']),
        'app.press.password' => $nullable($c['app']['press']['password']),
        'app.review.email' => $text($c['app']['review']['email']),
        'app.review.password' => $nullable($c['app']['review']['password']),
        'achievements.streaks_from' => $text($c['achievements']['streaks_from']),
        'achievements.rates_from' => $text($c['achievements']['rates_from']),
        'achievements.rarity_floor' => $c['achievements']['rarity_floor'],
        'ai_categorization.enabled' => $cat['enabled'],
        'ai_categorization.provider' => $text($cat['provider']),
        'ai_categorization.model' => $text($cat['model']),
        'ai_categorization.jev_ratio' => $cat['jev_ratio'],
        'ai_categorization.jev_unambiguous_threshold' => $cat['jev_unambiguous_threshold'],
        'ai_categorization.label_confidence' => $cat['label_confidence'],
        'ai_categorization.rule_confidence' => $cat['rule_confidence'],
        'ai_categorization.recurring_kind_confidence' => $cat['recurring_kind_confidence'],
        'ai_categorization.group_batch_size' => $cat['group_batch_size'],
        'ai_categorization.queue' => $text($cat['queue']),
        'ai_categorization.retry_delay' => $cat['retry_delay'],
        'ai_categorization.upsell_sample_rate' => $cat['upsell_sample_rate'],
        'ai_suggestions.provider' => $text($sug['provider']),
        'ai_suggestions.model' => $text($sug['model']),
        'ai_suggestions.min_group_count' => $sug['min_group_count'],
        'ai_suggestions.max_groups_sent' => $sug['max_groups_sent'],
        'ai_suggestions.group_batch_size' => $sug['group_batch_size'],
        'ai_suggestions.noise_token_fraction' => $sug['noise_token_fraction'],
        'ai_suggestions.confidence_floor' => $sug['confidence_floor'],
        'ai_suggestions.auto_select_confidence' => $sug['auto_select_confidence'],
        'ai_suggestions.overbroad_fraction' => $sug['overbroad_fraction'],
        'ai_suggestions.min_match_count' => $sug['min_match_count'],
        'ai_suggestions.eligibility_min_transactions' => $sug['eligibility_min_transactions'],
        'ai_suggestions.throttle_days' => $sug['throttle_days'],
        'ai_suggestions.consent_version' => $sug['consent_version'],
        'ai_suggestions.report.weeks' => $sug['report']['weeks'],
        'ai_suggestions.report.excluded_emails' => $sug['report']['excluded_emails'],
        'ai_reports.provider' => $text($c['ai_reports']['provider']),
        'ai_reports.model' => $text($c['ai_reports']['model']),
        'ai_reports.timeout' => $c['ai_reports']['timeout'],
        'ai.providers.gemini.key' => $nullable($providers['gemini']['key']),
        // `CreatesGeminiClient` and `CreatesOllamaClient` fall back on their own URL for a null one.
        'ai.providers.gemini.url' => $text($providers['gemini']['url'] ?? 'https://generativelanguage.googleapis.com/v1beta/'),
        'ai.providers.ollama.key' => $nullable($providers['ollama']['key']),
        'ai.providers.ollama.url' => $text($providers['ollama']['url'] ?? 'http://localhost:11434'),
        'ai.providers.openai-compatible.key' => $nullable($providers['openai-compatible']['key']),
        'ai.providers.openai-compatible.url' => $nullable($providers['openai-compatible']['url']),
        'services.typesafe.key' => $nullable($c['services']['typesafe']['key']),
        'services.typesafe.model' => $text($c['services']['typesafe']['model']),
        'services.typesafe.concurrency' => $c['services']['typesafe']['concurrency'],
        'services.typesafe.enabled' => $c['services']['typesafe']['enabled'],
        'ai_import_mapping.enabled' => $c['ai_import_mapping']['enabled'],
        'ai_import_mapping.free_users_enabled' => $c['ai_import_mapping']['free_users_enabled'],
        'ai_import_mapping.min_confidence' => $c['ai_import_mapping']['min_confidence'],
        'ai_import_mapping.attempts' => $c['ai_import_mapping']['attempts'],
        'ai_import_mapping.timeout_seconds' => $c['ai_import_mapping']['timeout_seconds'],
        'ai_import_mapping.report_every_minutes' => $c['ai_import_mapping']['report_every_minutes'],
        'ai_import_mapping.cache_ttl_days' => $c['ai_import_mapping']['cache_ttl_days'],
        'ai_monthly_summary.enabled' => $c['ai_monthly_summary']['enabled'],
        'ai_monthly_summary.provider' => $text($c['ai_monthly_summary']['provider']),
        'ai_monthly_summary.model' => $text($c['ai_monthly_summary']['model']),
        'ai_monthly_summary.timeout' => $c['ai_monthly_summary']['timeout'],
        'ai_monthly_summary.attempts' => $c['ai_monthly_summary']['attempts'],
        'ai_monthly_summary.max_length' => $c['ai_monthly_summary']['max_length'],
        'full_import.enabled' => $c['full_import']['enabled'],
        'monthly_summary.first_day' => $c['monthly_summary']['first_day'],
        'monthly_summary.last_day' => $c['monthly_summary']['last_day'],
        'monthly_summary.send_hour' => $c['monthly_summary']['send_hour'],
        'monthly_summary.fallback_timezone' => $text($c['monthly_summary']['fallback_timezone']),
        'monthly_summary.node_binary' => $text($c['monthly_summary']['node_binary']),
        'widgets.gateway.calls_per_minute' => $c['widgets']['gateway']['calls_per_minute'],
        'widgets.gateway.max_rows' => $c['widgets']['gateway']['max_rows'],
        'widgets.errors.reports_per_minute' => $c['widgets']['errors']['reports_per_minute'],
        'widgets.compiler.bun_binary' => $text($c['widgets']['compiler']['bun_binary']),
        'widgets.compiler.timeout' => $c['widgets']['compiler']['timeout'],
        'widgets.renderer.timeout' => $c['widgets']['renderer']['timeout'],
        'widgets.renderer.concurrency' => $c['widgets']['renderer']['concurrency'],
        'mail.from.address' => $text($c['mail']['from']['address']),
        'mail.from.name' => $text($c['mail']['from']['name']),
        'mail.drip_from.address' => $text($c['mail']['drip_from']['address']),
        'mail.drip_from.name' => $text($c['mail']['drip_from']['name']),
        'mail.drip_emails_enabled' => (bool) $c['mail']['drip_emails_enabled'],
        'mail.report_recipients' => $c['mail']['report_recipients'],
        'mail.email_verification_enabled' => (bool) $c['mail']['email_verification_enabled'],
        'mail.newsletter_senders.hi.address' => $text($c['mail']['newsletter_senders']['hi']['address']),
        'mail.newsletter_senders.hi.name' => $text($c['mail']['newsletter_senders']['hi']['name']),
        'mail.newsletter_senders.no_reply.address' => $text($c['mail']['newsletter_senders']['no_reply']['address']),
        'mail.newsletter_senders.no_reply.name' => $text($c['mail']['newsletter_senders']['no_reply']['name']),
        'mail.newsletter_senders.victor.address' => $text($c['mail']['newsletter_senders']['victor']['address']),
        'mail.newsletter_senders.victor.name' => $text($c['mail']['newsletter_senders']['victor']['name']),
        'mail.newsletter_senders.alvaro.address' => $text($c['mail']['newsletter_senders']['alvaro']['address']),
        'mail.newsletter_senders.alvaro.name' => $text($c['mail']['newsletter_senders']['alvaro']['name']),
        'auth.registration_enabled' => (bool) $c['auth']['registration_enabled'],
        'auth.password_timeout' => (int) $c['auth']['password_timeout'],
        'services.enablebanking.app_id' => $nullable($c['services']['enablebanking']['app_id']),
        'services.enablebanking.private_key_path' => $nullable($c['services']['enablebanking']['private_key_path']),
        'services.enablebanking.redirect_url' => $nullable($c['services']['enablebanking']['redirect_url']),
        'services.enablebanking.enabled' => $c['services']['enablebanking']['enabled'],
        'services.ses.topic_arn' => $nullable($c['services']['ses']['topic_arn']),
        'services.discord.webhook_url' => $nullable($c['services']['discord']['webhook_url']),
        'services.discord.ai_cohort_webhook_url' => $nullable($c['services']['discord']['ai_cohort_webhook_url']),
        'services.openai.apps_challenge' => $nullable($c['services']['openai']['apps_challenge']),
        'services.resend.key' => $nullable($c['services']['resend']['key']),
        // Symfony's `Cookie`: a falsy domain sets none, the secure flag is cast to a bool (null
        // decides from the request) and the `SameSite` is lowercased, '' setting none.
        'session.domain' => in_array($text($c['session']['domain']), ['', '0'], true) ? null : $text($c['session']['domain']),
        'session.secure' => $c['session']['secure'] === null ? null : (bool) $c['session']['secure'],
        'session.same_site' => $text($sameSite) === '' ? 'lax' : strtolower($text($sameSite)),
        // Handed to the frontend as set, and tested for its truth on the server.
        'subscriptions.enabled' => $c['subscriptions']['enabled'],
        'subscriptions.enabled.truth' => (bool) $c['subscriptions']['enabled'],
        'subscriptions.latam_pricing' => $c['subscriptions']['latam_pricing'],
        'subscriptions.default_plan' => $c['subscriptions']['default_plan'],
        'subscriptions.promo.enabled' => $c['subscriptions']['promo']['enabled'],
        'subscriptions.second_offer' => $c['subscriptions']['second_offer'],
        'subscriptions.second_offer_coupon.id' => $text($c['subscriptions']['second_offer_coupon']['id']),
        'subscriptions.retention_coupon.id' => $text($c['subscriptions']['retention_coupon']['id']),
        'subscriptions.free_plan_escape_delay_hours' => $c['subscriptions']['free_plan_escape_delay_hours'],
        'subscriptions.tax_rates' => $c['subscriptions']['tax_rates'],
        'subscriptions.products.pro' => $text($c['subscriptions']['products']['pro']),
        // `config('cashier.currency', 'eur')` returns a null one as it is.
        'cashier.currency' => $text($c['cashier']['currency']),
        'cashier.currency_locale' => $text($c['cashier']['currency_locale']),
        'cashier.key' => $truthy($c['cashier']['key']) ?? ($c['cashier']['key'] === '0' ? '0' : null),
        'cashier.secret' => $truthy($c['cashier']['secret']) ?? ($c['cashier']['secret'] === '0' ? '0' : null),
        'cashier.webhook.secret' => $truthy($c['cashier']['webhook']['secret']),
        // Stripe compares a boolean so that no signature expires, as with 0.
        'cashier.webhook.tolerance' => is_bool($c['cashier']['webhook']['tolerance']) ? 0 : (int) $c['cashier']['webhook']['tolerance'],
        // `makeCryptKey()`: a falsy key is read from its file.
        'passport.public_key' => $truthy($c['passport']['public_key']),
        'passport.private_key' => $truthy($c['passport']['private_key']),
        'mcp.authorization_server' => $nullable($c['mcp']['authorization_server']),
        'trusted_proxies' => $c['proxies'],
        'sentry.dsn' => $dsn($c['sentry']['dsn']),
        'sentry.release' => $nullable($c['sentry']['release']),
        // `empty($options['environment'])` takes `app()->environment()`.
        'sentry.environment' => empty($c['sentry']['environment']) ? $text($c['app']['env']) : $text($c['sentry']['environment']),
        'sentry.sample_rate' => $c['sentry']['sample_rate'],
        'sentry.traces_sample_rate' => $c['sentry']['traces_sample_rate'] ?? 0.0,
        'sentry.enable_logs' => $c['sentry']['enable_logs'] === true,
        'mail.default' => $text($c['mail']['default']),
        'mail.mailers.resend.key' => $text($c['services']['resend']['key']),
        // `MailManager` and Symfony test the scheme, username and password for their truth.
        'mail.mailers.smtp.scheme' => $truthy($c['mail']['mailers']['smtp']['scheme']),
        'mail.mailers.smtp.host' => $text($c['mail']['mailers']['smtp']['host']),
        'mail.mailers.smtp.port' => (int) $c['mail']['mailers']['smtp']['port'],
        'mail.mailers.smtp.username' => $truthy($c['mail']['mailers']['smtp']['username']),
        'mail.mailers.smtp.password' => $truthy($c['mail']['mailers']['smtp']['password']),
        'mail.mailers.smtp.local_domain' => $nullable($c['mail']['mailers']['smtp']['local_domain']),
        'services.ses.region' => $text($c['services']['ses']['region']),
        'services.ses.credentials' => $sesCredentials($c['services']['ses']),
    ];
};

foreach ($variables as $name) {
    $set($name, null);
}
$defaults = $settings($read());

$cases = [];
for ($i = 0; $i < 300; $i++) {
    $vars = [];
    foreach ($variables as $name) {
        $value = mt_rand(0, 2) === 0 ? $pick($raw) : null;
        $set($name, $value);
        if ($value !== null) {
            $vars[$name] = $value;
        }
    }

    // A `SameSite` Symfony refuses fails every response in PHP and stops Rust from starting.
    if (isset($vars['SESSION_SAME_SITE']) && ! in_array(strtolower((string) Env::get('SESSION_SAME_SITE')), ['', 'lax', 'strict', 'none'], true)) {
        $set('SESSION_SAME_SITE', null);
        unset($vars['SESSION_SAME_SITE']);
    }

    $current = $settings($read());
    $cases[] = ['vars' => $vars, 'settings' => array_filter(
        $current,
        fn (mixed $value, string $key): bool => $value !== $defaults[$key],
        ARRAY_FILTER_USE_BOTH,
    )];
}

echo json_encode(['defaults' => $defaults, 'cases' => $cases], JSON_THROW_ON_ERROR | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_PRESERVE_ZERO_FRACTION), "\n";
