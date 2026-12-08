<?php

return [

    /*
    |--------------------------------------------------------------------------
    | Application Name
    |--------------------------------------------------------------------------
    |
    | This value is the name of your application, which will be used when the
    | framework needs to place the application's name in a notification or
    | other UI elements where an application name needs to be displayed.
    |
    */

    'name' => env('APP_NAME', 'Laravel'),

    /*
    |--------------------------------------------------------------------------
    | Application Version
    |--------------------------------------------------------------------------
    |
    | The release in package.json, shown in the support dialog. Read here so
    | `config:cache` bakes it in once at boot instead of every request opening
    | and decoding package.json.
    |
    */

    'version' => json_decode((string) file_get_contents(base_path('package.json')))->version ?? '0.0.0',

    /*
    |--------------------------------------------------------------------------
    | Application Environment
    |--------------------------------------------------------------------------
    |
    | This value determines the "environment" your application is currently
    | running in. This may determine how you prefer to configure various
    | services the application utilizes. Set this in your ".env" file.
    |
    */

    'env' => env('APP_ENV', 'production'),

    /*
    |--------------------------------------------------------------------------
    | Application Debug Mode
    |--------------------------------------------------------------------------
    |
    | When your application is in debug mode, detailed error messages with
    | stack traces will be shown on every error that occurs within your
    | application. If disabled, a simple generic error page is shown.
    |
    */

    'debug' => (bool) env('APP_DEBUG', false),

    /*
    |--------------------------------------------------------------------------
    | Application URL
    |--------------------------------------------------------------------------
    |
    | This URL is used by the console to properly generate URLs when using
    | the Artisan command line tool. You should set this to the root of
    | the application so that it's available within Artisan commands.
    |
    */

    'url' => env('APP_URL', 'http://localhost'),

    /*
    |--------------------------------------------------------------------------
    | Application Timezone
    |--------------------------------------------------------------------------
    |
    | Here you may specify the default timezone for your application, which
    | will be used by the PHP date and date-time functions. The timezone
    | is set to "UTC" by default as it is suitable for most use cases.
    |
    */

    'timezone' => 'UTC',

    /*
    |--------------------------------------------------------------------------
    | Application Locale Configuration
    |--------------------------------------------------------------------------
    |
    | The application locale determines the default locale that will be used
    | by Laravel's translation / localization methods. This option can be
    | set to any locale for which you plan to have translation strings.
    |
    */

    'locale' => env('APP_LOCALE', 'en'),

    'fallback_locale' => env('APP_FALLBACK_LOCALE', 'en'),

    'faker_locale' => env('APP_FAKER_LOCALE', 'en_US'),

    /*
    |--------------------------------------------------------------------------
    | Encryption Key
    |--------------------------------------------------------------------------
    |
    | This key is utilized by Laravel's encryption services and should be set
    | to a random, 32 character string to ensure that all encrypted values
    | are secure. You should do this prior to deploying the application.
    |
    */

    'cipher' => 'AES-256-CBC',

    'key' => env('APP_KEY'),

    'previous_keys' => [
        ...array_filter(
            explode(',', (string) env('APP_PREVIOUS_KEYS', ''))
        ),
    ],

    /*
    |--------------------------------------------------------------------------
    | Maintenance Mode Driver
    |--------------------------------------------------------------------------
    |
    | These configuration options determine the driver used to determine and
    | manage Laravel's "maintenance mode" status. The "cache" driver will
    | allow maintenance mode to be controlled across multiple machines.
    |
    | Supported drivers: "file", "cache"
    |
    */

    'maintenance' => [
        'driver' => env('APP_MAINTENANCE_DRIVER', 'file'),
        'store' => env('APP_MAINTENANCE_STORE', 'database'),
    ],

    /*
     * The accounts allowed into /admin, comma-separated. Unset means nobody is
     * an admin: User::isAdmin() fails closed rather than matching an empty
     * email.
     */
    'admin_email' => env('ADMIN_EMAIL'),

    'demo' => [
        'enabled' => env('DEMO_ENABLED', true),
        'email' => env('DEMO_EMAIL', 'demo@whisper.money'),
        'password' => env('DEMO_PASSWORD', 'demo'),
    ],

    /*
     * The press account: one shared login handed out to journalists so they can
     * try the AI Connector without registering or connecting a real bank. Its
     * credentials are public by design (they go out in a press email and may be
     * printed in an article), so the defaults are hardcoded rather than
     * env-driven: a deploy that never sets these still has a working account.
     */
    'press' => [
        'email' => env('PRESS_EMAIL', 'prensa@whisper.money'),
        'password' => env('PRESS_PASSWORD', '123456789'),
    ],

    /*
     * The app-store reviewer account: the login handed to OpenAI with the
     * ChatGPT app directory submission. Unlike the press password this one is
     * not public, so it only comes from the environment, and the daily reset
     * skips the account until it is set.
     */
    'review' => [
        'email' => env('REVIEW_EMAIL', 'openai-review@whisper.money'),
        'password' => env('REVIEW_PASSWORD'),
    ],

];
