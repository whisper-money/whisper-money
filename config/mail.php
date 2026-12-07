<?php

return [

    /*
    |--------------------------------------------------------------------------
    | Drip Emails
    |--------------------------------------------------------------------------
    |
    | This option controls whether drip emails are sent to new users upon
    | registration. When disabled, no welcome, onboarding, promo code,
    | import help, or feedback emails will be scheduled.
    |
    */

    'drip_emails_enabled' => env('DRIP_EMAILS_ENABLED', true),

    'admin_email' => env('ADMIN_EMAIL'),

    /**
     * Comma-separated recipients of the internal owner reports.
     */
    'report_recipients' => array_values(array_filter(array_map(
        'trim',
        explode(',', (string) env('REPORT_RECIPIENTS', '')),
    ))),

    /*
    |--------------------------------------------------------------------------
    | Email Verification
    |--------------------------------------------------------------------------
    |
    | When disabled, new users are automatically verified at registration.
    | This is useful for local development where emails are not delivered.
    | Enabled by default for production environments.
    |
    */

    'email_verification_enabled' => env('EMAIL_VERIFICATION_ENABLED', true),

    /*
    |--------------------------------------------------------------------------
    | Default Mailer
    |--------------------------------------------------------------------------
    |
    | This option controls the default mailer that is used to send all email
    | messages unless another mailer is explicitly specified when sending
    | the message. All additional mailers can be configured within the
    | "mailers" array. Examples of each type of mailer are provided.
    |
    */

    'default' => env('MAIL_MAILER', 'ses'),

    /*
    |--------------------------------------------------------------------------
    | Mailer Configurations
    |--------------------------------------------------------------------------
    |
    | Here you may configure all of the mailers used by your application plus
    | their respective settings. Several examples have been configured for
    | you and you are free to add your own as your application requires.
    |
    | Laravel supports a variety of mail "transport" drivers that can be used
    | when delivering an email. You may specify which one you're using for
    | your mailers below. You may also add additional mailers if needed.
    |
    | Supported: "smtp", "sendmail", "mailgun", "ses", "ses-v2",
    |            "postmark", "resend", "log", "array",
    |            "failover", "roundrobin"
    |
    */

    'mailers' => [

        'smtp' => [
            'transport' => 'smtp',
            'scheme' => env('MAIL_SCHEME'),
            'url' => env('MAIL_URL'),
            'host' => env('MAIL_HOST', '127.0.0.1'),
            'port' => env('MAIL_PORT', 2525),
            'username' => env('MAIL_USERNAME'),
            'password' => env('MAIL_PASSWORD'),
            'timeout' => null,
            'local_domain' => env('MAIL_EHLO_DOMAIN', parse_url((string) env('APP_URL', 'http://localhost'), PHP_URL_HOST)),
        ],

        'ses' => [
            'transport' => 'ses',
        ],

        'postmark' => [
            'transport' => 'postmark',
            // 'message_stream_id' => env('POSTMARK_MESSAGE_STREAM_ID'),
            // 'client' => [
            //     'timeout' => 5,
            // ],
        ],

        'resend' => [
            'transport' => 'resend',
        ],

        'sendmail' => [
            'transport' => 'sendmail',
            'path' => env('MAIL_SENDMAIL_PATH', '/usr/sbin/sendmail -bs -i'),
        ],

        'log' => [
            'transport' => 'log',
            'channel' => env('MAIL_LOG_CHANNEL'),
        ],

        'array' => [
            'transport' => 'array',
        ],

        'failover' => [
            'transport' => 'failover',
            'mailers' => [
                'smtp',
                'log',
            ],
            'retry_after' => 60,
        ],

        'roundrobin' => [
            'transport' => 'roundrobin',
            'mailers' => [
                'ses',
                'postmark',
            ],
            'retry_after' => 60,
        ],

    ],

    /*
    |--------------------------------------------------------------------------
    | Global "From" Address
    |--------------------------------------------------------------------------
    |
    | You may wish for all emails sent by your application to be sent from
    | the same address. Here you may specify a name and address that is
    | used globally for all emails that are sent by your application.
    |
    */

    'from' => [
        'address' => env('MAIL_FROM_ADDRESS', 'no-reply@whisper.money'),
        'name' => env('MAIL_FROM_NAME', 'Whisper Money'),
    ],

    'drip_from' => [
        'address' => env('MAIL_DRIP_FROM_ADDRESS', 'hi@whisper.money'),
        'name' => env('MAIL_DRIP_FROM_NAME', 'Álvaro and Víctor'),
    ],

    /*
    |--------------------------------------------------------------------------
    | Newsletter Senders
    |--------------------------------------------------------------------------
    |
    | The closed list of identities a newsletter can be sent from, keyed by
    | what `newsletters.sender` stores. Replies go back to the sender itself,
    | unless `reply_to` names another key: nobody reads no-reply@, so replies
    | to it land in the shared hi@ inbox.
    |
    */

    'newsletter_default_sender' => 'hi',

    'newsletter_senders' => [
        'hi' => [
            'address' => env('MAIL_NEWSLETTER_HI_ADDRESS', 'hi@whisper.money'),
            'name' => env('MAIL_NEWSLETTER_HI_NAME', 'Álvaro y Víctor'),
        ],
        'no_reply' => [
            'address' => env('MAIL_NEWSLETTER_NO_REPLY_ADDRESS', 'no-reply@whisper.money'),
            'name' => env('MAIL_NEWSLETTER_NO_REPLY_NAME', 'Whisper Money'),
            'reply_to' => 'hi',
        ],
        'victor' => [
            'address' => env('MAIL_NEWSLETTER_VICTOR_ADDRESS', 'victor@whisper.money'),
            'name' => env('MAIL_NEWSLETTER_VICTOR_NAME', 'Víctor de Whisper Money'),
        ],
        'alvaro' => [
            'address' => env('MAIL_NEWSLETTER_ALVARO_ADDRESS', 'alvaro@whisper.money'),
            'name' => env('MAIL_NEWSLETTER_ALVARO_NAME', 'Álvaro de Whisper Money'),
        ],
    ],

];
