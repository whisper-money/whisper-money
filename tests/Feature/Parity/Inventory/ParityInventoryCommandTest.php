<?php

use App\Services\Parity\Inventory\InventoryGenerator;
use Illuminate\Support\Facades\File;
use Tests\Fixtures\Parity\Inventory\DuplicateIdCollector;

const INVENTORY_COMMAND_SCRATCH = 'storage/framework/testing/parity-inventory-command';

const INVENTORY_COMMAND_RUST = 'tests/Fixtures/Parity/Rust';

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
        fn (array $item): array => $item['id'] === 'command:achievements:sweep' ? ['covered_by' => ['tests/Feature/ATest.php::it works']] + $item : $item,
        $document['items'],
    );
    File::put($path, json_encode($document));

    $this->artisan('parity:inventory', ['--output' => $output])->assertSuccessful();

    $item = collect(json_decode(File::get($path), true)['items'])->firstWhere('id', 'command:achievements:sweep');
    expect($item['covered_by'])->toBe(['tests/Feature/ATest.php::it works']);
});

test('--check passes on a fresh inventory and fails on a stale one, writing nothing', function () {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';
    $path = base_path($output);

    $this->artisan('parity:inventory', ['--output' => $output, '--check' => true])->assertFailed();
    expect(File::exists($path))->toBeFalse();

    $this->artisan('parity:inventory', ['--output' => $output])->assertSuccessful();
    $this->artisan('parity:inventory', ['--output' => $output, '--check' => true])->assertSuccessful();

    File::put($path, str_replace('"kind": "route"', '"kind": "stale"', File::get($path)));
    $this->artisan('parity:inventory', ['--output' => $output, '--check' => true])
        ->expectsOutputToContain('out of date')
        ->assertFailed();
});

test('warns about vanished ids that had progress recorded on them', function () {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';
    File::ensureDirectoryExists(dirname(base_path($output)));
    File::put(base_path($output), json_encode(['items' => [['id' => 'job:App\Jobs\Renamed', 'rust_status' => 'done']]]));

    $this->artisan('parity:inventory', ['--output' => $output])
        ->expectsOutputToContain('job:App\Jobs\Renamed')
        ->assertSuccessful();
});

test('refuses two items with the same id', function () {
    app(InventoryGenerator::class)->generate([DuplicateIdCollector::class]);
})->throws(LogicException::class, 'Duplicate inventory id [fixture:same]');

test('takes the Rust status of every item from the markers, and the share Rust implements per kind', function () {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';
    File::ensureDirectoryExists(dirname(base_path($output)));
    File::put(base_path($output), json_encode(['items' => [
        ['id' => 'job:App\Jobs\SyncBankingConnectionJob', 'rust_status' => 'done', 'rust_ref' => 'rust/src/gone.rs:1'],
    ]]));

    $this->artisan('parity:inventory', ['--output' => $output, '--rust' => INVENTORY_COMMAND_RUST.'/valid'])
        ->expectsOutputToContain('[route:GET /up] is marked done, and marked again elsewhere')
        ->expectsOutputToContain('inertia')
        ->expectsOutputToContain('%')
        ->assertSuccessful();

    $items = collect(json_decode(File::get(base_path($output)), true)['items'])->keyBy('id');

    expect($items['route:GET /up'])->toMatchArray(['rust_status' => 'done', 'rust_ref' => INVENTORY_COMMAND_RUST.'/valid/pages.rs:8'])
        ->and($items['route:GET /privacy'])->toMatchArray(['rust_status' => 'done', 'rust_ref' => INVENTORY_COMMAND_RUST.'/valid/pages.rs:2'])
        ->and($items['inertia:privacy'])->toMatchArray(['rust_status' => 'done', 'rust_ref' => INVENTORY_COMMAND_RUST.'/valid/routes/web.rs:11'])
        ->and($items['job:App\Jobs\SyncBankingConnectionJob'])->toMatchArray(['rust_status' => 'missing', 'rust_ref' => null]);

    $this->artisan('parity:inventory', ['--output' => $output, '--rust' => INVENTORY_COMMAND_RUST.'/valid', '--check' => true])->assertSuccessful();
    $this->artisan('parity:inventory', ['--output' => $output, '--rust' => INVENTORY_COMMAND_RUST.'/missing', '--check' => true])->assertFailed();
});

test('refuses markers of unknown ids or malformed ones, writing nothing', function (string $fixture, string $message) {
    $output = INVENTORY_COMMAND_SCRATCH.'/inventory.json';

    $this->artisan('parity:inventory', ['--output' => $output, '--rust' => INVENTORY_COMMAND_RUST.'/'.$fixture])
        ->expectsOutputToContain($message)
        ->assertFailed();

    $this->artisan('parity:inventory', ['--output' => $output, '--rust' => INVENTORY_COMMAND_RUST.'/'.$fixture, '--check' => true])
        ->assertFailed();

    expect(File::exists(base_path($output)))->toBeFalse();
})->with([
    'unknown id' => ['unknown', INVENTORY_COMMAND_RUST.'/unknown/lib.rs:5: route:GET /no-such-route'],
    'malformed' => ['malformed', 'is not directly above the code that implements it'],
    'missing directory' => ['missing', 'is not a directory'],
]);
