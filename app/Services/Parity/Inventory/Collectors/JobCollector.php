<?php

namespace App\Services\Parity\Inventory\Collectors;

/**
 * Every job class under `app/Jobs`.
 */
class JobCollector extends ConstructedClassCollector
{
    public function kind(): string
    {
        return 'job';
    }

    protected function directory(): string
    {
        return 'Jobs';
    }
}
