<?php

/*
 * Prompts as laravel/ai sends them to Gemini and answers as it reads them, for
 * `prompts_match_the_ones_php_sends` in `rust/tests/ai_client.rs`: an agent with structured output
 * prompted with assorted texts against canned answers (plain JSON, fenced JSON, a failed
 * interaction, error statuses…). No provider is reached: `Http::fake()` answers every request.
 * Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/ai-prompts-by-php.php > rust/tests/fixtures/ai-prompts-by-php.json
 */

use App\Ai\Agents\TransactionCategorizationAgent;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Facades\Http;
use Laravel\Ai\Enums\Lab;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config(['ai.providers.gemini.key' => 'fixture-key', 'ai.providers.gemini.url' => 'https://gemini.test/v1beta/']);
Http::preventStrayRequests();

$output = fn (string $text): array => [
    'id' => 'interaction',
    'status' => 'completed',
    'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
];

$texts = [
    '{"transactions":[{"ref":"a","text":"MERCADONA 1234 / Valencia","amount":-23.5}]}',
    'Café, crème brûlée — 😀 \\ "quoted" <tag> & more',
    "multi\nline\ttext",
];
$answers = [
    'plain json' => [200, $output('{"results":[{"ref":"a","category_index":3,"confidence":0.92,"merchant_unambiguous":true}]}')],
    'fenced json' => [200, $output("Sure:\n```json\n{\"results\":[]}\n```")],
    'unpaired fence' => [200, $output("```json\n{\"results\":[{\"ref\":\"b\",\"confidence\":0.4,\"merchant_unambiguous\":false}]}``")],
    'a list' => [200, $output('[1,2]')],
    'not json' => [200, $output('no idea')],
    'two output steps' => [200, ['status' => 'completed', 'steps' => [
        ['type' => 'thought', 'summary' => [['type' => 'text', 'text' => 'thinking']]],
        ['type' => 'model_output', 'content' => [['type' => 'text', 'text' => '{"results":']]],
        ['type' => 'model_output', 'content' => [['type' => 'text', 'text' => '[]}']]],
    ]]],
    'failed interaction' => [200, ['status' => 'failed', 'errors' => [['code' => 'INTERNAL', 'message' => 'boom']]]],
    'blocked interaction' => [200, ['status' => 'failed', 'errors' => [['code' => 'SAFETY', 'message' => 'blocked']]]],
    'error body' => [200, ['error' => ['code' => 500, 'message' => 'Backend error']]],
    'rate limited' => [429, ['error' => ['message' => 'slow down']]],
    'overloaded' => [503, ['error' => ['message' => 'overloaded']]],
    'overloaded, retry after 0s' => [503, ['error' => ['message' => 'overloaded']], ['Retry-After' => '0']],
    'rate limited, retry after 60s' => [429, ['error' => ['message' => 'slow down']], ['Retry-After' => '60']],
    'out of quota' => [429, ['error' => ['code' => 'insufficient_quota']]],
    'invalid key' => [400, [['error' => ['message' => 'bad key', 'details' => [['reason' => 'API_KEY_INVALID']]]]]],
    'unauthorized' => [401, ['error' => ['message' => 'no']]],
    'bad request' => [400, ['error' => ['message' => 'bad']]],
];

$errorKind = fn (Throwable $error): string => match (class_basename($error)) {
    'RateLimitedException' => 'rate_limited',
    'ProviderOverloadedException' => 'overloaded',
    'InsufficientCreditsException' => 'insufficient_credits',
    'InvalidApiKeyException' => 'invalid_api_key',
    'ProviderConnectionException' => 'connection',
    'RequestException' => 'request',
    'AiException' => 'response',
    default => class_basename($error),
};

$current = null;
Http::fake(function () use (&$current) {
    return Http::response($current[1], $current[0], $current[2] ?? []);
});

$cases = [];
foreach ($answers as $name => $answer) {
    [$status, $body] = $answer;
    foreach ($texts as $index => $text) {
        $current = $answer;
        $before = count(Http::recorded());
        $agent = new TransactionCategorizationAgent;

        try {
            $response = $agent->prompt($text, provider: Lab::Gemini, model: 'gemini-flash-latest');
            $outcome = ['structured' => (object) ($response->structured ?? []), 'answer' => $response->text];
        } catch (Throwable $error) {
            $outcome = ['error' => $errorKind($error), 'message' => $error->getMessage()];
        }

        $sent = Http::recorded()->slice($before)->map(fn (array $pair): array => [
            'url' => $pair[0]->url(),
            'key' => $pair[0]->header('x-goog-api-key')[0] ?? null,
            'body' => $pair[0]->body(),
        ])->values()->all();

        $cases[] = [
            'name' => "{$name} #{$index}",
            'text' => $text,
            'response' => ['status' => $status, 'body' => json_encode($body), 'headers' => (object) ($answer[2] ?? [])],
            'sent' => $sent,
            ...$outcome,
        ];
    }
}

echo json_encode([
    'instructions' => (string) (new TransactionCategorizationAgent)->instructions(),
    'cases' => $cases,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";
