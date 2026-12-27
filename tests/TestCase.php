<?php

namespace Tests;

use Illuminate\Foundation\Testing\TestCase as BaseTestCase;
use Tests\Support\Parity\RunsAgainstParityTarget;

abstract class TestCase extends BaseTestCase
{
    use RunsAgainstParityTarget;

    protected function setUp(): void
    {
        $this->skipWhenNotPortableToRust();

        parent::setUp();

        config(['subscriptions.enabled' => false]);
    }
}
