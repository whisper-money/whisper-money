<?php

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\InventoryRepository;
use Illuminate\Support\Facades\File;

const INVENTORY_SCRATCH = 'storage/framework/testing/parity-inventory';

afterEach(function () {
    File::deleteDirectory(base_path(INVENTORY_SCRATCH));
});

test('a new item gets the default rust status and no coverage', function () {
    $merged = app(InventoryRepository::class)->merge([], [InventoryItem::make('job', 'App\Jobs\A', 'app/Jobs/A.php:9')], []);

    expect($merged)->toBe([[
        'id' => 'job:App\Jobs\A',
        'kind' => 'job',
        'source' => 'app/Jobs/A.php:9',
        'signature' => [],
        'rust_status' => 'missing',
        'rust_ref' => null,
        'covered_by' => [],
    ]]);
});

test('merging keeps the fields other steps own, refreshes the generated ones and the Rust status, and drops vanished items', function () {
    $existing = [
        'job:App\Jobs\A' => [
            'id' => 'job:App\Jobs\A',
            'source' => 'app/Jobs/A.php:1',
            'rust_status' => 'done',
            'rust_ref' => 'rust/src/jobs/a.rs:3',
            'covered_by' => ['tests/Feature/ATest.php::it works'],
        ],
        'job:App\Jobs\Gone' => ['id' => 'job:App\Jobs\Gone', 'rust_status' => 'done'],
    ];
    $existing['job:App\Jobs\A']['notes'] = 'a field a later step added';

    $merged = app(InventoryRepository::class)->merge($existing, [
        InventoryItem::make('job', 'App\Jobs\B', 'app/Jobs/B.php:5'),
        InventoryItem::make('job', 'App\Jobs\A', 'app/Jobs/A.php:9', ['constructor' => []]),
    ], ['job:App\Jobs\B' => ['rust_status' => 'partial', 'rust_ref' => 'rust/src/jobs/b.rs:7']]);

    expect(array_column($merged, 'id'))->toBe(['job:App\Jobs\A', 'job:App\Jobs\B'])
        ->and($merged[0])->toMatchArray([
            'source' => 'app/Jobs/A.php:9',
            'signature' => ['constructor' => []],
            'rust_status' => 'missing',
            'rust_ref' => null,
            'covered_by' => ['tests/Feature/ATest.php::it works'],
            'notes' => 'a field a later step added',
        ])
        ->and($merged[1])->toMatchArray(['rust_status' => 'partial', 'rust_ref' => 'rust/src/jobs/b.rs:7']);
});

test('lists the vanished ids that had progress recorded on them', function () {
    $path = base_path(INVENTORY_SCRATCH.'/inventory.json');
    File::ensureDirectoryExists(dirname($path));
    File::put($path, json_encode(['items' => [
        ['id' => 'job:Kept', 'rust_status' => 'done'],
        ['id' => 'job:Untouched', 'rust_status' => 'missing', 'rust_ref' => null, 'covered_by' => []],
        ['id' => 'job:Started', 'rust_status' => 'partial'],
        ['id' => 'job:Covered', 'covered_by' => ['tests/Feature/ATest.php::it works']],
    ]]));

    expect(app(InventoryRepository::class)->orphans($path, [InventoryItem::make('job', 'Kept', 'app/Jobs/Kept.php:1')]))
        ->toBe(['job:Started', 'job:Covered']);
});

test('writes pretty-printed JSON it can read back', function () {
    $path = base_path(INVENTORY_SCRATCH.'/inventory.json');
    $repository = app(InventoryRepository::class);

    $repository->write($path, [InventoryItem::make('route', 'GET /a', 'routes/web.php:3', ['uri' => '/a'])], []);

    expect(File::get($path))->toContain("{\n    \"items\": [")->toEndWith("}\n")->toContain('"uri": "/a"')
        ->and($repository->read($path))->toHaveKey('route:GET /a');
});

test('reading a missing file gives an empty inventory', function () {
    expect(app(InventoryRepository::class)->read(base_path(INVENTORY_SCRATCH.'/missing.json')))->toBe([]);
});

test('a step records its fields over the ones on disk, never over the generated or the Rust ones', function () {
    $existing = ['job:App\Jobs\A' => ['id' => 'job:App\Jobs\A', 'covered_by' => ['tests/Feature/OldTest.php::it ran']]];

    $merged = app(InventoryRepository::class)->merge(
        $existing,
        [InventoryItem::make('job', 'App\Jobs\A', 'app/Jobs/A.php:9'), InventoryItem::make('job', 'App\Jobs\B', 'app/Jobs/B.php:9')],
        ['job:App\Jobs\A' => ['rust_status' => 'done', 'rust_ref' => 'rust/src/jobs.rs:3']],
        [
            'job:App\Jobs\A' => ['covered_by' => ['tests/Feature/ATest.php::it works'], 'kind' => 'forged', 'rust_status' => 'missing'],
            'job:App\Jobs\B' => ['covered_by' => null],
        ],
    );

    expect($merged[0])->toMatchArray(['kind' => 'job', 'rust_status' => 'done', 'covered_by' => ['tests/Feature/ATest.php::it works']])
        ->and($merged[1]['covered_by'])->toBeNull();
});
