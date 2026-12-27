<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;
use PhpParser\Node\Arg;
use PhpParser\Node\Expr\Array_;
use PhpParser\Node\Expr\FuncCall;

/**
 * Writing config (`config([...])`, `Config::set()`) changes PHP's in-memory config;
 * a remote server needs the config hook (T8). Reading config is fine.
 */
final class ConfigRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        $writesConfig = $test->callsFunction(['config'], $this->setsValues(...))
            || $test->staticCalls(['Config'], ['set']) !== []
            || $test->callsMethodOn(['config'], ['set']);

        return $writesConfig ? [Reason::needsHook('config')] : [];
    }

    private function setsValues(FuncCall $call): bool
    {
        $first = $call->args[0] ?? null;

        return $first instanceof Arg && $first->value instanceof Array_;
    }
}
