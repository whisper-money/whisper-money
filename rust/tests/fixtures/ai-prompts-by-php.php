<?php

/*
 * Prompts as laravel/ai sends them to each provider the app can name (Gemini, Ollama, an
 * OpenAI-compatible endpoint) and answers as it reads them, for `prompts_match_the_ones_php_sends`
 * in `rust/tests/ai_client.rs`: an agent with structured output prompted with assorted texts, and
 * one without, against canned answers (plain JSON, fenced JSON, error bodies, error statuses…).
 * No provider is reached: `Http::fake()` answers every request. Regenerate from the repository root:
 *
 *     php rust/tests/fixtures/ai-prompts-by-php.php > rust/tests/fixtures/ai-prompts-by-php.json
 */

use App\Ai\Agents\ReportSummaryAgent;
use App\Ai\Agents\TransactionCategorizationAgent;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Support\Facades\Http;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

config([
    'ai.providers.gemini.key' => 'fixture-key',
    'ai.providers.gemini.url' => 'https://gemini.test/v1beta/',
    'ai.providers.ollama.key' => '',
    'ai.providers.ollama.url' => 'http://ollama.test:11434/',
    'ai.providers.openai-compatible.key' => 'compat-key',
    'ai.providers.openai-compatible.url' => 'https://compat.test/v1/',
]);
Http::preventStrayRequests();

$structured = '{"results":[{"ref":"a","category_index":3,"confidence":0.92,"merchant_unambiguous":true}]}';
$fenced = "Sure:\n```json\n{\"results\":[]}\n```";

/** The failed statuses every driver reads through `HandlesFailoverErrors`. */
$statuses = [
    'rate limited' => [429, ['error' => ['message' => 'slow down']]],
    'overloaded' => [503, ['error' => ['message' => 'overloaded']]],
    'overloaded, retry after 0s' => [503, ['error' => ['message' => 'overloaded']], ['Retry-After' => '0']],
    'rate limited, retry after 60s' => [429, ['error' => ['message' => 'slow down']], ['Retry-After' => '60']],
    'out of quota' => [429, ['error' => ['code' => 'insufficient_quota']]],
    'invalid key' => [400, [['error' => ['message' => 'bad key', 'details' => [['reason' => 'API_KEY_INVALID']]]]]],
    'unauthorized' => [401, ['error' => ['message' => 'no']]],
    'bad request' => [400, ['error' => ['message' => 'bad']]],
    'not found' => [404, ['error' => "model 'gemma3:12b' not found"]],
];

$gemini = fn (string $text): array => [
    'id' => 'interaction',
    'status' => 'completed',
    'steps' => [['type' => 'model_output', 'content' => [['type' => 'text', 'text' => $text]]]],
    'usage' => ['total_input_tokens' => 12, 'total_output_tokens' => 7],
];
$ollama = fn (?string $text): array => [
    'model' => 'gemma3:12b',
    'message' => array_filter(['role' => 'assistant', 'content' => $text], fn ($value) => $value !== null),
    'done' => true,
    'done_reason' => 'stop',
    'prompt_eval_count' => 12,
    'eval_count' => 7,
];
$compatible = fn (?string $text): array => [
    'id' => 'chatcmpl-1',
    'model' => 'orcarouter/auto',
    'choices' => [['index' => 0, 'message' => ['role' => 'assistant', 'content' => $text], 'finish_reason' => 'stop']],
    'usage' => ['prompt_tokens' => 12, 'completion_tokens' => 7],
];

$providers = [
    'gemini' => ['gemini-flash-latest', [
        'plain json' => [200, $gemini($structured)],
        'fenced json' => [200, $gemini($fenced)],
        'unpaired fence' => [200, $gemini("```json\n{\"results\":[{\"ref\":\"b\",\"confidence\":0.4,\"merchant_unambiguous\":false}]}``")],
        'a list' => [200, $gemini('[1,2]')],
        'not json' => [200, $gemini('no idea')],
        'two output steps' => [200, ['status' => 'completed', 'steps' => [
            ['type' => 'thought', 'summary' => [['type' => 'text', 'text' => 'thinking']]],
            ['type' => 'model_output', 'content' => [['type' => 'text', 'text' => '{"results":']]],
            ['type' => 'model_output', 'content' => [['type' => 'text', 'text' => '[]}']]],
        ]]],
        'failed interaction' => [200, ['status' => 'failed', 'errors' => [['code' => 'INTERNAL', 'message' => 'boom']]]],
        'blocked interaction' => [200, ['status' => 'failed', 'errors' => [['code' => 'SAFETY', 'message' => 'blocked']]]],
        'error body' => [200, ['error' => ['code' => 500, 'message' => 'Backend error']]],
        ...$statuses,
    ]],
    'ollama' => ['gemma3:12b', [
        'plain json' => [200, $ollama($structured)],
        'fenced json' => [200, $ollama($fenced)],
        'not json' => [200, $ollama('no idea')],
        'no content' => [200, $ollama(null)],
        'error body' => [200, ['error' => "model 'gemma3:12b' not found, try pulling it first"]],
        'empty body' => [200, '{}'],
        ...$statuses,
    ]],
    'openai-compatible' => ['orcarouter/auto', [
        'plain json' => [200, $compatible($structured)],
        'fenced json' => [200, $compatible($fenced)],
        'a list' => [200, $compatible('[1,2]')],
        'not json' => [200, $compatible('no idea')],
        'null content' => [200, $compatible(null)],
        'no choices' => [200, ['id' => 'chatcmpl-1', 'object' => 'chat.completion']],
        'error body' => [200, ['error' => ['type' => 'invalid_request_error', 'message' => 'Unknown model']]],
        'error string' => [200, ['error' => 'boom']],
        ...$statuses,
    ]],
];

$texts = [
    '{"transactions":[{"ref":"a","text":"MERCADONA 1234 / Valencia","amount":-23.5}]}',
    'Café, crème brûlée — 😀 \\ "quoted" <tag> & more',
    "multi\nline\ttext",
];

$errorKind = fn (Throwable $error): string => match (class_basename($error)) {
    'RateLimitedException' => 'rate_limited',
    'ProviderOverloadedException' => 'overloaded',
    'InsufficientCreditsException' => 'insufficient_credits',
    'InvalidApiKeyException' => 'invalid_api_key',
    'ProviderConnectionException' => 'connection',
    'RequestException' => 'request',
    'AiException' => 'response',
    'InvalidArgumentException' => 'invalid_argument',
    default => class_basename($error),
};

$current = null;
Http::fake(function () use (&$current) {
    return Http::response($current[1], $current[0], $current[2] ?? []);
});

$summaryAgent = new ReportSummaryAgent('Fixture context.');
$cases = [];
foreach ($providers as $provider => [$model, $answers]) {
    foreach ($answers as $name => $answer) {
        $prompts = array_map(fn (string $text): array => [$text, true], $texts);
        // The plain-text agent, once per answer: its prompt carries no schema.
        $prompts[] = ['Write the summary.', false];

        foreach ($prompts as $index => [$text, $isStructured]) {
            $current = $answer;
            $before = count(Http::recorded());
            $agent = $isStructured ? new TransactionCategorizationAgent : $summaryAgent;

            try {
                $response = $agent->prompt($text, provider: $provider, model: $model);
                $outcome = [
                    'structured' => (object) ($isStructured ? ($response->structured ?? []) : []),
                    'answer' => $response->text,
                ];
            } catch (Throwable $error) {
                $outcome = ['error' => $errorKind($error), 'message' => $error->getMessage()];
            }

            $sent = Http::recorded()->slice($before)->map(fn (array $pair): array => [
                'url' => $pair[0]->url(),
                'key' => $pair[0]->header('x-goog-api-key')[0] ?? null,
                'authorization' => $pair[0]->header('Authorization')[0] ?? null,
                'content_type' => $pair[0]->header('Content-Type')[0] ?? null,
                'body' => $pair[0]->body(),
            ])->values()->all();

            $cases[] = [
                'name' => "{$provider}: {$name} #{$index}",
                'provider' => $provider,
                'model' => $model,
                'structured_prompt' => $isStructured,
                'text' => $text,
                'response' => ['status' => $answer[0], 'body' => is_string($answer[1]) ? $answer[1] : json_encode($answer[1]), 'headers' => (object) ($answer[2] ?? [])],
                'sent' => $sent,
                ...$outcome,
            ];
        }
    }
}

echo json_encode([
    'instructions' => (string) (new TransactionCategorizationAgent)->instructions(),
    'plain_instructions' => (string) $summaryAgent->instructions(),
    'cases' => $cases,
], JSON_PRETTY_PRINT | JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_PRESERVE_ZERO_FRACTION), "\n";
