<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;

/**
 * Finds every item of one kind in the PHP app.
 */
interface Collector
{
    /**
     * The kind prefix of the ids this collector emits, e.g. `route`.
     */
    public function kind(): string;

    /**
     * @return iterable<InventoryItem>
     */
    public function collect(): iterable;
}
