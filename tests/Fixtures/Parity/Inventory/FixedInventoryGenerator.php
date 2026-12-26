<?php

namespace Tests\Fixtures\Parity\Inventory;

use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;

/**
 * An inventory generator that returns the given items instead of the app's.
 */
class FixedInventoryGenerator extends InventoryGenerator
{
    /**
     * @param  list<InventoryItem>  $items
     */
    public function __construct(private array $items) {}

    /**
     * Makes the container hand out a generator returning $items.
     *
     * @param  list<InventoryItem>  $items
     */
    public static function bind(array $items): void
    {
        app()->instance(InventoryGenerator::class, new self($items));
    }

    public function generate(?array $collectors = null): array
    {
        return $this->items;
    }
}
