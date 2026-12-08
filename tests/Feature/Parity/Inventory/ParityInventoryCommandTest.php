<?php

use App\Services\Parity\Inventory\InventoryGenerator;
use Illuminate\Support\Facades\File;
use Tests\Fixtures\Parity\Inventory\DuplicateIdCollector;

const INVENTORY_COMMAND_SCRATCH = 'storage/framework/testing/parity-inventory-command';

afterEach(function () {
    File::deleteDirectory(base_path(INVENTORY_COMMAND_SCRATCH));
});

test('writes the inventory sorted by id and prints a summary per kind', function () {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';

    $this->artisan('parity:inventory', ['--output' => $output])
        ->expectsOutputToContain('route')
        ->expectsOutputToContain('total')
        ->assertSuccessful();

    $ids = array_column(json_decode(File::get(base_path($output)), true)['items'], 'id');
    $sorted = $ids;
    sort($sorted, SORT_STRING);

    expect($ids)->toBe($sorted)
        ->toContain('route:GET /accounts/{account}', 'job:App\Jobs\SyncBankingConnectionJob', 'command:achievements:sweep');
});

test('running it twice changes nothing, and keeps what later steps recorded', function () {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';
    $path = base_path($output);

    $this->artisan('parity:inventory', ['--output' => $output])->assertSuccessful();
    $first = File::get($path);

    $this->artisan('parity:inventory', ['--output' => $output])->assertSuccessful();
    expect(File::get($path))->toBe($first);

    $document = json_decode($first, true);
    $document['items'] = array_map(
        fn (array $item): array => $item['id'] === 'command:achievements:sweep' ? ['rust_status' => 'done'] + $item : $item,
        $document['items'],
    );
    File::put($path, json_encode($document));

    $this->artisan('parity:inventory', ['--output' => $output])->assertSuccessful();

    $item = collect(json_decode(File::get($path), true)['items'])->firstWhere('id', 'command:achievements:sweep');
    expect($item['rust_status'])->toBe('done');
});

test('refuses two items with the same id', function () {
    app(InventoryGenerator::class)->generate([DuplicateIdCollector::class]);
})->throws(LogicException::class, 'Duplicate inventory id [fixture:same]');
