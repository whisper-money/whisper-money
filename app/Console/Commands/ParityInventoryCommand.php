<?php

namespace App\Console\Commands;

use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use App\Services\Parity\Inventory\Rust\InvalidRustMarkersException;
use App\Services\Parity\Inventory\Rust\RustMarker;
use App\Services\Parity\Inventory\Rust\RustMarkerScanner;
use App\Services\Parity\Inventory\Rust\RustStatuses;
use Illuminate\Console\Command;

class ParityInventoryCommand extends Command
{
    protected $signature = 'parity:inventory
        {--output=parity/inventory.json : Where to write the inventory: an absolute path, or relative to the repository root}
        {--rust=rust/src : Where to read the Rust `// @parity` markers from: an absolute path, or relative to the repository root}
        {--check : Write nothing; fail when the file on disk is not what the code generates}';

    protected $description = 'List everything the Rust backend must implement (routes, jobs, commands…) and how much of it the Rust markers claim, into parity/inventory.json';

    public function handle(InventoryGenerator $generator, InventoryRepository $repository, RustMarkerScanner $scanner): int
    {
        $items = $generator->generate();
        $output = (string) $this->option('output');
        $path = str_starts_with($output, '/') ? $output : base_path($output);

        $rust = $this->rustStatuses($scanner, $items);

        if ($rust === null) {
            return self::FAILURE;
        }

        if ($this->option('check')) {
            return $this->check($repository, $path, $items, $rust);
        }

        $orphans = $repository->orphans($path, $items);
        $repository->write($path, $items, $rust->byId);

        $this->summary($items, $rust);
        $this->components->info("Wrote {$output}.");

        if ($orphans !== []) {
            $this->components->warn('These ids are gone, and the Rust status or coverage recorded on them with them. Move it to their new id if they were renamed:');
            $this->components->bulletList($orphans);
        }

        return self::SUCCESS;
    }

    /**
     * The statuses the Rust markers give the items, or null (after saying
     * why) when a marker can't be read or claims an id the inventory hasn't.
     *
     * @param  list<InventoryItem>  $items
     */
    private function rustStatuses(RustMarkerScanner $scanner, array $items): ?RustStatuses
    {
        try {
            $markers = $scanner->scan((string) $this->option('rust'));
        } catch (InvalidRustMarkersException $exception) {
            $this->components->error('These Rust parity markers are malformed:');
            $this->components->bulletList($exception->problems);

            return null;
        }

        $rust = RustStatuses::resolve($markers, array_map(fn (InventoryItem $item): string => $item->id, $items));

        if ($rust->unknown !== []) {
            $this->components->error('These Rust parity markers claim ids the inventory doesn\'t have (a typo, or the PHP item was renamed):');
            $this->components->bulletList($rust->unknown);

            return null;
        }

        foreach ($rust->duplicates as $id => $refs) {
            $this->components->warn("[{$id}] is marked done in more than one place: ".implode(', ', $refs).'.');
        }

        return $rust;
    }

    /**
     * @param  list<InventoryItem>  $items
     */
    private function check(InventoryRepository $repository, string $path, array $items, RustStatuses $rust): int
    {
        if (is_file($path) && file_get_contents($path) === $repository->render($path, $items, $rust->byId)) {
            $this->components->info('The inventory is up to date.');

            return self::SUCCESS;
        }

        $this->components->error('The inventory is out of date: run `php artisan parity:inventory` and commit the result.');

        return self::FAILURE;
    }

    /**
     * Items per kind, and how much of them Rust implements: a done item
     * counts 1, a partial one 0.5.
     *
     * @param  list<InventoryItem>  $items
     */
    private function summary(array $items, RustStatuses $rust): void
    {
        $score = fn (InventoryItem $item): float => match ($rust->byId[$item->id]['rust_status'] ?? null) {
            RustMarker::DONE => 1.0,
            RustMarker::PARTIAL => 0.5,
            default => 0.0,
        };
        $row = fn (string $kind, array $items): array => [
            $kind,
            count($items),
            sprintf('%.1f %%', array_sum(array_map($score, $items)) / max(1, count($items)) * 100),
        ];

        $this->table(['Kind', 'Items', 'Rust'], collect($items)
            ->groupBy(fn (InventoryItem $item): string => $item->kind)
            ->sortKeys()
            ->map(fn ($group, string $kind): array => $row($kind, $group->all()))
            ->push($row('total', $items))
            ->values()
            ->all());
    }
}
