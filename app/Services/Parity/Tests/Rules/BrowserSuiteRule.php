<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\Suite;
use App\Services\Parity\Tests\TestScope;

/**
 * Browser tests drive a real browser against a served app, so they port by
 * pointing the browser at the Rust server (T9).
 */
final class BrowserSuiteRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        return $test->suite === Suite::Browser ? [Reason::note('browser')] : [];
    }
}
