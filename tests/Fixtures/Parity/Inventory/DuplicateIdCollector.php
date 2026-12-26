<?php

namespace Tests\Fixtures\Parity\Inventory;

use App\Services\Parity\Inventory\Collectors\Collector;
use App\Services\Parity\Inventory\InventoryItem;

/**
 * Emits the same id twice, which the generator must refuse.
 */
class DuplicateIdCollector implements Collector
{
    public function kind(): string
    {
        return 'fixture';
    }

    public function collect(): iterable
    {
        yield InventoryItem::make('fixture', 'same', 'a.php:1');
        yield InventoryItem::make('fixture', 'same', 'b.php:2');
    }
}
