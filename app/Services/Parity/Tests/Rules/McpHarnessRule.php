<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Tests that call MCP tools through the in-process server harness
 * (`WhisperMoneyServer::actingAs($user)->tool(...)`). They make no HTTP request, so
 * they stay in-process, but the surface they test is reachable over HTTP: this note
 * sets them apart from service tests as candidates for a remote MCP driver.
 */
final class McpHarnessRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        $usesHarness = array_filter(
            $test->staticCalls(['*'], ['actingAs', 'tool', 'resource', 'prompt']),
            fn (string $call): bool => str_ends_with(explode('::', $call)[0], 'Server'),
        ) !== [];

        return $usesHarness ? [Reason::note('mcp-harness')] : [];
    }
}
