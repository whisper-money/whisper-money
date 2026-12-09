<?php

namespace App\Console\Commands;

use App\Services\Parity\Coverage\CoverageMap;
use App\Services\Parity\Coverage\CoverageMapper;
use App\Services\Parity\Coverage\CoverageReport;
use App\Services\Parity\Coverage\TestNames;
use App\Services\Parity\Inventory\InventoryGenerator;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use App\Services\Parity\Inventory\Rust\InvalidRustMarkersException;
use App\Services\Parity\Inventory\Rust\RustMarkerScanner;
use App\Services\Parity\Inventory\Rust\RustStatuses;
use App\Services\Parity\JsonFile;
use Illuminate\Console\Command;

/**
 * Regenerates `parity/inventory.json` like `parity:inventory` (Rust statuses included) and records on it
 * which tests cover each item (`covered_by`), then lists the items none covers
 * in `parity/gaps.json`, from a per-test coverage file of the PHP suite. Producing that file runs the whole suite with
 * coverage, so it is a manual step, not a CI check: `--help` prints the command.
 */
class ParityCoverageCommand extends Command
{
    protected $signature = 'parity:coverage
        {--from=build/parity-coverage.php : The per-test coverage file written by `pest --coverage-php`}
        {--inventory=parity/inventory.json : The inventory to regenerate and record `covered_by` in}
        {--tests=parity/tests.json : The test catalog that names the tests}
        {--gaps=parity/gaps.json : Where to write the items no test covers}
        {--rust=rust/src : Where to read the Rust `// @parity` markers from, as `parity:inventory` does}';

    protected $description = 'Record which tests cover each inventory item and list the gaps, from a per-test coverage run';

    /**
     * pcov must see the route files and the packages whose routes and middleware are inventory
     * items, not only app/; `--passthru-php` hands the settings to every parallel worker.
     */
    protected $help = <<<'HELP'
        Generate the coverage file first. It runs the whole suite with per-test coverage, which
        takes a while; Browser tests are left out, as they run the app in a separate process.
        `--passthru-php` only reaches the workers of a `--parallel` run: without `--parallel`, give
        the same `-d` settings to php itself (`php -d pcov.enabled=1 ... ./vendor/bin/pest ...`).

          ./vendor/bin/pest --parallel --exclude-testsuite=Browser \
            --passthru-php="-d pcov.enabled=1 -d pcov.directory=$PWD -d 'pcov.exclude=~/vendor/(?!laravel/(fortify|passport|mcp|cashier|sanctum)/)~'" \
            --coverage-filter=routes --coverage-filter=vendor/laravel/fortify/src \
            --coverage-filter=vendor/laravel/passport/src --coverage-filter=vendor/laravel/mcp/src \
            --coverage-filter=vendor/laravel/cashier/src --coverage-filter=vendor/laravel/sanctum/src \
            --coverage-php=build/parity-coverage.php

        Then run `php artisan parity:coverage` and commit parity/inventory.json and parity/gaps.json.

        An item is covered by every test that executes a line of its code: a route's action or
        closure body, a job's or command's handle(), a form request's rules()... The granularity
        is coarse on purpose: a schedule entry is covered when its command runs, a policy when any
        ability runs, a mailable when any of its methods runs. `covered_by` is null when coverage
        can't tell: enums, config keys and middleware groups (declarations, or read at boot),
        redirect and view routes (framework code only), closures and render calls that fit on
        the lines defining them, classes whose code is all inherited or in a shared trait (a form
        request reusing its parent's rules(), a policy made of a shared trait), and code outside
        the collected directories. Arrow functions (`fn () =>`) count as closures that fit on their
        definition lines: pcov marks their body as run when they are defined.
        HELP;

    public function handle(InventoryGenerator $generator, InventoryRepository $repository, CoverageMapper $mapper, RustMarkerScanner $scanner): int
    {
        $from = $this->path('from');

        if (! is_file($from)) {
            $this->components->error("No coverage file at {$from}: `php artisan parity:coverage --help` shows how to generate it.");

            return self::FAILURE;
        }

        $items = $generator->generate();
        $rust = $this->rustStatuses($scanner, $items);

        if ($rust === null) {
            $this->components->error('The Rust parity markers are not valid: `php artisan parity:inventory` says why. Nothing was written.');

            return self::FAILURE;
        }

        $map = $mapper->map($items, CoverageReport::fromFile($from, base_path()), TestNames::fromCatalog($this->path('tests')));

        if ($map->unresolvableItems !== []) {
            $this->components->error('The code of these items is gone, so the coverage file is older than the code or the inventory collectors are broken. Nothing was written:');
            $this->components->bulletList(array_map(fn (string $id, string $why): string => "{$id}: {$why}", array_keys($map->unresolvableItems), $map->unresolvableItems));

            return self::FAILURE;
        }

        $repository->write($this->path('inventory'), $items, $rust->byId, $map->recorded());
        JsonFile::put($this->path('gaps'), JsonFile::encode(['gaps' => (object) $map->gaps()]));

        $this->summary($map);
        $this->components->info("Wrote {$this->option('inventory')} and {$this->option('gaps')}.");
        $this->warnAbout($map->unmatchedTests, 'tests in the coverage file have no ID in '.$this->option('tests').', so what they cover is not credited to them: run `php artisan parity:classify` if the catalog is stale.');
        $this->warnAbout($map->ambiguousTests, 'coverage test names stand for several test IDs (Pest flattens their names alike), and credit all of them.');

        return self::SUCCESS;
    }

    /**
     * The Rust statuses `parity:inventory` would record, so that regenerating the
     * inventory here keeps them; null when the markers are not valid.
     *
     * @param  list<InventoryItem>  $items
     */
    private function rustStatuses(RustMarkerScanner $scanner, array $items): ?RustStatuses
    {
        try {
            $rust = RustStatuses::resolve($scanner->scan((string) $this->option('rust')), array_map(fn (InventoryItem $item): string => $item->id, $items));
        } catch (InvalidRustMarkersException) {
            return null;
        }

        return $rust->unknown === [] ? $rust : null;
    }

    /**
     * @param  list<string>  $tests
     */
    private function warnAbout(array $tests, string $message): void
    {
        if ($tests === []) {
            return;
        }

        $this->components->warn(count($tests).' '.$message.($this->output->isVerbose() ? '' : ' Run with -v to list them.'));

        if ($this->output->isVerbose()) {
            $this->components->bulletList($tests);
        }
    }

    private function summary(CoverageMap $map): void
    {
        $this->table(
            ['Kind', 'Items', 'Covered', 'Gaps', 'N/A', 'Covered %'],
            array_map(fn (array $row): array => [
                $row['kind'], $row['items'], $row['covered'], $row['gaps'], $row['not_applicable'],
                $row['percent'] === null ? '-' : "{$row['percent']} %",
            ], $map->summary()),
        );
    }

    private function path(string $option): string
    {
        $value = (string) $this->option($option);

        return str_starts_with($value, '/') ? $value : base_path($value);
    }
}
