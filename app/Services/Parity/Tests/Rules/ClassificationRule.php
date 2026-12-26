<?php

namespace App\Services\Parity\Tests\Rules;

use App\Services\Parity\Tests\TestScope;

/**
 * One static check deciding whether a test can run over HTTP against an external
 * server (portable) or needs the PHP process it runs in (in-process).
 */
interface ClassificationRule
{
    /**
     * @return list<Reason>
     */
    public function reasons(TestScope $test): array;
}
