<?php

namespace App\Console\Commands;

use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use Illuminate\Console\Command;

class ParityInventoryCommand extends Command
{
    protected $signature = 'parity:inventory
        {--output=parity/inventory.json : Where to write the inventory: an absolute path, or relative to the repository root}
        {--check : Write nothing; fail when the file on disk is not what the code generates}';

    protected $description = 'List everything the Rust backend must implement (routes, jobs, commands…) into parity/inventory.json';

    public function handle(InventoryGenerator $generator, InventoryRepository $repository): int
    {
        $items = $generator->generate();
        $output = (string) $this->option('output');
        $path = str_starts_with($output, '/') ? $output : base_path($output);

        if ($this->option('check')) {
            return $this->check($repository, $path, $items);
        }

        $orphans = $repository->orphans($path, $items);
        $repository->write($path, $items);

        $this->summary($items);
        $this->components->info("Wrote {$output}.");

        if ($orphans !== []) {
            $this->components->warn('These ids are gone, and the Rust status or coverage recorded on them with them. Move it to their new id if they were renamed:');
            $this->components->bulletList($orphans);
        }

        return self::SUCCESS;
    }

    /**
     * @param  list<InventoryItem>  $items
     */
    private function check(InventoryRepository $repository, string $path, array $items): int
    {
        if (is_file($path) && file_get_contents($path) === $repository->render($path, $items)) {
            $this->components->info('The inventory is up to date.');

            return self::SUCCESS;
        }

        $this->components->error('The inventory is out of date: run `php artisan parity:inventory` and commit the result.');

        return self::FAILURE;
    }

    /**
     * @param  list<InventoryItem>  $items
     */
    private function summary(array $items): void
    {
        $this->table(['Kind', 'Items'], collect($items)
            ->countBy(fn (InventoryItem $item): string => $item->kind)
            ->sortKeys()
            ->map(fn (int $count, string $kind): array => [$kind, $count])
            ->push(['total', count($items)])
            ->values()
            ->all());
    }
}
