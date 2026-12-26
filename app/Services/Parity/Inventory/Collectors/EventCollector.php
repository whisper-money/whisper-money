<?php

namespace App\Services\Parity\Inventory\Collectors;

/**
 * Every event class under `app/Events`.
 */
class EventCollector extends ConstructedClassCollector
{
    public function kind(): string
    {
        return 'event';
    }

    protected function directory(): string
    {
        return 'Events';
    }
}
