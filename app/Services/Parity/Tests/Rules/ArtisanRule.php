<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * Artisan commands run inside the test process. In-process for now; a remote
 * command hook may make them portable later.
 */
final class ArtisanRule implements ClassificationRule
{
    public function reasons(TestScope $test): array
    {
        $runsArtisan = $test->callsTestCase(['artisan'])
            || $test->staticCalls(['Artisan'], ['call', 'queue']) !== [];

        return $runsArtisan ? [Reason::inProcessOnly('artisan')] : [];
    }
}
