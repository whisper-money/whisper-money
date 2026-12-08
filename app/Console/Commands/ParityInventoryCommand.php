<?php

namespace App\Console\Commands;

use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use Illuminate\Console\Command;

class ParityInventoryCommand extends Command
{
    protected $signature = 'parity:inventory
        {--output=parity/inventory.json : Where to write the inventory, relative to the repository root}';

    protected $description = 'List everything the Rust backend must implement (routes, jobs, commands…) into parity/inventory.json';

    public function handle(InventoryGenerator $generator, InventoryRepository $repository): int
    {
        $items = $generator->generate();
        $output = (string) $this->option('output');

        $repository->write(base_path($output), $items);

        $this->table(['Kind', 'Items'], collect($items)
            ->countBy(fn (InventoryItem $item): string => $item->kind)
            ->sortKeys()
            ->map(fn (int $count, string $kind): array => [$kind, $count])
            ->push(['total', count($items)])
            ->values()
            ->all());

        $this->components->info("Wrote {$output}.");

        return self::SUCCESS;
    }
}
