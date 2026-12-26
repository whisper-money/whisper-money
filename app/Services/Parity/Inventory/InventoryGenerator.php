<?php

namespace App\Services\Parity\Inventory;

use App\Services\Parity\Inventory\Collectors\Collector;
use LogicException;

/**
 * Runs every collector and returns their items sorted by id, refusing ids
 * that two items share: an id is what later steps attach their data to.
 */
class InventoryGenerator
{
    /** @var list<class-string<Collector>> */
    private const array COLLECTORS = [
        Collectors\ApiResourceCollector::class,
        Collectors\CommandCollector::class,
        Collectors\ConfigKeyCollector::class,
        Collectors\EnumCollector::class,
        Collectors\EventCollector::class,
        Collectors\FeatureCollector::class,
        Collectors\FormRequestCollector::class,
        Collectors\InertiaPageCollector::class,
        Collectors\JobCollector::class,
        Collectors\ListenerCollector::class,
        Collectors\MailableCollector::class,
        Collectors\McpCollector::class,
        Collectors\MiddlewareCollector::class,
        Collectors\NotificationCollector::class,
        Collectors\ObserverCollector::class,
        Collectors\PolicyCollector::class,
        Collectors\RouteCollector::class,
        Collectors\ScheduleCollector::class,
    ];

    /**
     * @param  list<class-string<Collector>>|null  $collectors  defaults to every collector
     * @return list<InventoryItem>
     */
    public function generate(?array $collectors = null): array
    {
        $items = [];

        foreach ($collectors ?? self::COLLECTORS as $collector) {
            foreach (app($collector)->collect() as $item) {
                if (isset($items[$item->id])) {
                    throw new LogicException("Duplicate inventory id [{$item->id}] from {$item->source} and {$items[$item->id]->source}.");
                }

                $items[$item->id] = $item;
            }
        }

        ksort($items, SORT_STRING);

        return array_values($items);
    }
}
