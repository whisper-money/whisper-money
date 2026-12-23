<?php

/*
 * What PHP answers to random `POST /oauth/register` requests, and the client each leaves, for
 * `oauth_registration_parity.rs`; and what `parse_url()` reads in random URIs, which decides where
 * a client may have its codes sent.
 *
 * Regenerate from the repository root, against a migrated scratch database:
 *
 *     APP_ENV=testing DB_DATABASE=<scratch> php rust/tests/fixtures/oauth-register-by-php.php \
 *         > rust/tests/fixtures/oauth-register-by-php.json
 */

use Illuminate\Contracts\Http\Kernel;
use Illuminate\Http\Request;
use Illuminate\Support\Facades\DB;

require __DIR__.'/forecast-scenarios.php';

mt_srand(20261224);
config(['app.debug' => false]);

$hosts = [
    'claude.ai', 'chatgpt.com', 'www.perplexity.ai', 'enterprise.perplexity.ai', 'localhost', '127.0.0.1', '[::1]',
    'CLAUDE.AI', 'Localhost', 'perplexity.ai', 'evil.test', 'claude.ai.evil.test', 'evil-claude.ai', 'claude.ai.',
    '127.0.0.1.evil.test', '127.1', '[::ffff:127.0.0.1]', '0.0.0.0', 'cláude.ai', 'claude.ai\\@evil.test', '',
];
$scheme = fn (): string => $pick(['https', 'https', 'https', 'https', 'http', 'http', 'http', 'HTTPS', 'Http', 'myapp', 'cursor', 'javascript', 'file', 'ftp', '']);
$port = fn (): string => $pick(['', '', '', '', ':', ':80', ':443', ':0', ':53682', ':65535', ':65536', ':99999', ':123456', ':x', ':80a', ':-1', ':+80', ': 80']);
$credentials = fn (): string => $pick(['', '', '', '', '', '', 'user@', 'user:pass@', '@', ':@', '127.0.0.1:x@', 'claude.ai@', 'a@b@']);
$tail = fn (): string => $pick(['/callback', '/callback', '/cb?next=/a%20b', '/', '', '?x=1', '#x', '/a b', '/ñ', '/@evil.test', '/a:80', '\\evil.test', '/%zz', "/'\"<b>"]);
$oddities = [
    'https:claude.ai', 'https:/claude.ai/cb', '//claude.ai/cb', '//claude.ai:80/cb', '//a:b', '/callback', 'callback', 'claude.ai:80',
    'claude.ai:80/cb', 'claude.ai:123456', 'mailto:me@example.test', 'mailto:80x', 'https://', 'https:', ':80', ':', '://x', 'https:///cb',
    'file:///c:/x', 'file://host/x', 'a?b:80', '/a:80', '/a:80/b', '/a:', '1:2:3', '//[::1]:80', 'http://[::1', 'http://::1/cb',
    'http://localhost:80:90/cb', "https://claude.ai\t/cb", 'https://claude.ai%00/cb', 'x:/y', 'myapp:/oauth', 'myapp:oauth', 'a b:80/c', 'a b:c',
    '//x:', '//:80', 'a_b://claude.ai/cb', 'ht tp://claude.ai', '?https://claude.ai/', 'x#a:80', 'https://claude.ai:443:443/cb', '//a:00/b:70',
    'a:0/x:99', '/x:0:7',
];
$uri = fn (): string => mt_rand(0, 9) === 0 ? $pick($oddities) : $scheme().$pick(['://', '://', '://', '://', '://', '://', ':/', ':', '//']).$credentials().$pick($hosts).$port().$tail();
$goodUri = fn (): string => $pick([
    'https://claude.ai/api/mcp/auth_callback', 'https://chatgpt.com/connector/oauth/x', 'https://www.perplexity.ai/rest/connections/oauth_callback',
    'https://enterprise.perplexity.ai/cb?a=1', 'http://localhost:53682/callback', 'http://127.0.0.1/cb', 'http://[::1]:9/cb', 'http://LOCALHOST:1/cb',
]);
$anyUri = fn (): mixed => match (mt_rand(0, 14)) {
    0, 1, 2, 3 => $uri(),
    4 => $pick([null, 7, true, '', '  ', ['https://claude.ai/cb'], 'https://claude.ai/'.str_repeat('a', $pick([1005, 1006, 1007]))]),
    5 => '  '.$goodUri().' ',
    default => $goodUri(),
};
$uris = function () use ($anyUri, $goodUri, $pick): mixed {
    return match (mt_rand(0, 17)) {
        0 => $pick([null, '', [], 'https://evil.test/cb', 'https://claude.ai/cb', 5, false, 'x']),
        1 => ['web' => $goodUri(), 'cli' => $anyUri()],
        // Keys a dotted path can't tell apart, some of them hiding a URI that has to be refused.
        15 => $pick([
            fn (): array => ['a' => $goodUri(), 'a.b' => $anyUri()], fn (): array => ['' => $anyUri()], fn (): array => ['.b' => $anyUri()],
            fn (): array => ['' => 'HTTPS://evil.test/cb'], fn (): array => ['.b' => 'javascript:alert(1)'],
            fn (): array => ['a.b' => 'HTTPS://evil.test/cb', 'a' => $goodUri()], fn (): array => ['*' => $anyUri()],
            fn (): array => [1 => $goodUri(), 0 => $goodUri()],
        ])(),
        2 => array_map(fn (): string => $goodUri(), range(1, $pick([9, 10, 11]))),
        3, 4, 5 => [$anyUri(), $anyUri(), $anyUri()],
        default => [$anyUri()],
    };
};
$name = fn (): mixed => $pick([
    'Claude', 'Claude Code', "O'Brien & <b>Sons</b>", 'Aplicación ñ 🚀', '  Budget Sync  ', '', '   ', null, 7, false, ['a'],
    str_repeat('ñ', 255), str_repeat('n', 256), '0',
]);
$page = fn (): mixed => $pick([
    'https://claude.ai/logo.png', 'HTTP://claude.ai', 'http://localhost', 'ftp://claude.ai/logo.png', 'httpx://a.b', 'logo.png', '', null, 5,
    'https://claude.ai/'.str_repeat('a', $pick([2030, 2031])), 'javascript:alert(1)', ['x'],
]);

$registrations = [];
for ($i = 0; $i < 1200; $i++) {
    $input = [];
    foreach (['client_name' => [$name, 7], 'name' => [$name, 3], 'redirect_uris' => [$uris, 19], 'logo_uri' => [$page, 2], 'client_uri' => [$page, 2]] as $field => [$value, $odds]) {
        if (mt_rand(0, 19) < $odds + ($field === 'client_name' ? 5 : 0)) {
            $input[$field] = $value();
        }
    }
    if (mt_rand(0, 3) === 0) {
        $input += ['grant_types' => ['authorization_code'], 'token_endpoint_auth_method' => 'client_secret_post', 'scope' => 'api:use'];
    }
    if (mt_rand(0, 4) === 0) {
        $input = array_reverse($input, true);
    }

    $kind = $pick(['json', 'json', 'json', 'json', 'form', 'query', 'raw']);
    $url = '/oauth/register';
    [$type, $body] = match ($kind) {
        'json' => ['application/json', json_encode($input === [] ? new stdClass : $input)],
        'form' => ['application/x-www-form-urlencoded', http_build_query($input)],
        'query' => ['application/json', '{}'],
        'raw' => ['application/json', $pick(['', 'null', '[]', '"x"', '5', '{"redirect_uris": [', '["https://claude.ai/cb"]', 'client_name=x'])],
    };
    if ($kind === 'query') {
        $url .= '?'.http_build_query($input);
    }

    DB::beginTransaction();
    $before = DB::table('oauth_clients')->pluck('id');
    $fields = [];
    if ($kind === 'form') {
        parse_str($body, $fields);
    }
    $request = Request::create($url, 'POST', $fields, [], [], ['CONTENT_TYPE' => $type], $body);
    $response = app(Kernel::class)->handle($request);
    $json = json_decode($response->getContent(), true);
    $id = $json['client_id'] ?? null;
    if ($id !== null) {
        $json['client_id'] = strlen($id);
    }
    $rows = DB::table('oauth_clients')->whereNotIn('id', $before)->get()
        ->map(fn (stdClass $row): array => [
            'owner_type' => $row->owner_type, 'owner_id' => $row->owner_id, 'name' => $row->name, 'secret' => $row->secret,
            'provider' => $row->provider, 'redirect_uris' => $row->redirect_uris, 'grant_types' => $row->grant_types, 'revoked' => $row->revoked,
            'dated' => $row->created_at !== null && $row->created_at === $row->updated_at,
        ])->all();
    DB::rollBack();

    $registrations[] = ['url' => $url, 'type' => $type, 'body' => $body, 'status' => $response->getStatusCode(), 'json' => $json, 'clients' => $rows];
}

$urls = [];
foreach ($oddities as $url) {
    $urls[$url] = true;
}
while (count($urls) < 4000) {
    $url = $uri();
    if (mt_rand(0, 2) === 0) {
        // Characters the parser turns on, at random places.
        for ($edits = mt_rand(1, 4); $edits > 0; $edits--) {
            $characters = mb_str_split($url);
            array_splice($characters, mt_rand(0, count($characters)), mt_rand(0, 2), $pick([[':'], ['/'], ['@'], ['['], [']'], ['?'], ['#'], ['0'], ['-'], ['.'], []]));
            $url = implode('', $characters);
        }
    }
    $urls[$url] = true;
}
$read = function (string $url): ?array {
    $parts = parse_url($url);

    return $parts === false ? null : array_map(fn (string $part): string|int|null => $parts[$part] ?? null, ['scheme', 'user', 'pass', 'host', 'port']);
};

echo json_encode([
    'registrations' => $registrations,
    'urls' => array_map(fn (string|int $url): array => [(string) $url, $read((string) $url)], array_keys($urls)),
], JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_THROW_ON_ERROR), "\n";
