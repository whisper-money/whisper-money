<?php

namespace App\Services\Parity\Tests;

use App\Services\Parity\Tests\Rules\ArtisanRule;
use App\Services\Parity\Tests\Rules\BrowserSuiteRule;
use App\Services\Parity\Tests\Rules\ClassificationRule;
use App\Services\Parity\Tests\Rules\ClockRule;
use App\Services\Parity\Tests\Rules\ConfigRule;
use App\Services\Parity\Tests\Rules\FakesRule;
use App\Services\Parity\Tests\Rules\McpHarnessRule;
use App\Services\Parity\Tests\Rules\MocksRule;
use App\Services\Parity\Tests\Rules\NoHttpCallRule;
use App\Services\Parity\Tests\Rules\QueryCountRule;
use App\Services\Parity\Tests\Rules\Reason;
use App\Services\Parity\Tests\Rules\UnitSuiteRule;

/**
 * Runs every rule over a test: in-process when any rule says so, portable otherwise,
 * with the names of the rules that fired as reasons.
 */
final readonly class TestClassifier
{
    /**
     * @param  list<ClassificationRule>  $rules
     */
    public function __construct(private array $rules = [
        new UnitSuiteRule,
        new BrowserSuiteRule,
        new MocksRule,
        new ArtisanRule,
        new NoHttpCallRule,
        new McpHarnessRule,
        new QueryCountRule,
        new FakesRule,
        new ClockRule,
        new ConfigRule,
    ]) {}

    /**
     * @return array{class: string, reasons: list<string>}
     */
    public function classify(TestScope $test): array
    {
        $reasons = [];

        foreach ($this->rules as $rule) {
            $reasons = [...$reasons, ...$rule->reasons($test)];
        }

        $inProcess = array_filter($reasons, fn (Reason $reason): bool => $reason->keepsInProcess) !== [];
        $names = array_values(array_unique(array_map(fn (Reason $reason): string => $reason->name, $reasons)));
        sort($names);

        return [
            'class' => ($inProcess ? Portability::InProcess : Portability::Portable)->value,
            'reasons' => $names,
        ];
    }
}
