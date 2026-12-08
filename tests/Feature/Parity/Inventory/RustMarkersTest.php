<?php

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Rust\InvalidRustMarkersException;
use App\Services\Parity\Inventory\Rust\RustMarker;
use App\Services\Parity\Inventory\Rust\RustMarkerScanner;
use App\Services\Parity\Inventory\Rust\RustStatus;
use App\Services\Parity\Inventory\Rust\RustStatuses;

const RUST_MARKER_FIXTURES = 'tests/Fixtures/Parity/Rust';

test('reads the markers of every .rs file, pointing each at the code below it', function () {
    $markers = app(RustMarkerScanner::class)->scan(RUST_MARKER_FIXTURES.'/valid');

    expect(array_map(fn (RustMarker $marker): array => [$marker->id, $marker->status->value, $marker->ref], $markers))->toBe([
        ['route:GET /privacy', 'done', RUST_MARKER_FIXTURES.'/valid/pages.rs:2'],
        ['route:GET /up', 'done', RUST_MARKER_FIXTURES.'/valid/pages.rs:8'],
        ['route:GET /up', 'done', RUST_MARKER_FIXTURES.'/valid/routes/web.rs:5'],
        ['route:GET /privacy', 'partial', RUST_MARKER_FIXTURES.'/valid/routes/web.rs:11'],
        ['inertia:privacy', 'done', RUST_MARKER_FIXTURES.'/valid/routes/web.rs:11'],
    ]);
});

test('lists every marker without an id or without code right below it', function () {
    try {
        app(RustMarkerScanner::class)->scan(RUST_MARKER_FIXTURES.'/malformed');
    } catch (InvalidRustMarkersException $exception) {
        expect($exception->problems)->toBe([
            RUST_MARKER_FIXTURES.'/malformed/lib.rs:1: expected `// @parity <kind>:<key> [partial|done]`.',
            RUST_MARKER_FIXTURES.'/malformed/lib.rs:4: expected `// @parity <kind>:<key> [partial|done]`.',
            RUST_MARKER_FIXTURES.'/malformed/lib.rs:7: [route:GET /dangling] is not directly above the code that implements it.',
            RUST_MARKER_FIXTURES.'/malformed/lib.rs:11: [route:GET /end-of-file] is not directly above the code that implements it.',
            RUST_MARKER_FIXTURES.'/malformed/lib.rs:14: [route:GET /above-a-brace] is not directly above the code that implements it.',
        ]);

        return;
    }

    $this->fail('The malformed markers were accepted.');
});

test('refuses a missing directory, which would mark every item missing', function () {
    app(RustMarkerScanner::class)->scan(RUST_MARKER_FIXTURES.'/missing');
})->throws(InvalidRustMarkersException::class, RUST_MARKER_FIXTURES.'/missing is not a directory.');

test('an item with several markers takes the best status, and its first marker of that status as ref', function () {
    $statuses = RustStatuses::resolve([
        new RustMarker('route:GET /a', RustStatus::Partial, 'rust/src/a.rs:1'),
        new RustMarker('route:GET /a', RustStatus::Done, 'rust/src/a.rs:9'),
        new RustMarker('route:GET /a', RustStatus::Done, 'rust/src/b.rs:3'),
        new RustMarker('job:B', RustStatus::Partial, 'rust/src/b.rs:7'),
        new RustMarker('job:B', RustStatus::Partial, 'rust/src/b.rs:12'),
    ], ['route:GET /a', 'job:B', 'job:C']);

    expect($statuses->byId)->toBe([
        'job:B' => ['rust_status' => 'partial', 'rust_ref' => 'rust/src/b.rs:7'],
        'route:GET /a' => ['rust_status' => 'done', 'rust_ref' => 'rust/src/a.rs:9'],
    ])->and($statuses->unknown)->toBe([])
        ->and($statuses->of('job:C'))->toBe(RustStatus::Missing);
});

test('reports markers of ids the inventory has not, and the other markers of an id marked done', function () {
    $statuses = RustStatuses::resolve([
        new RustMarker('route:GET /a', RustStatus::Done, 'rust/src/a.rs:1'),
        new RustMarker('route:GET /a', RustStatus::Done, 'rust/src/b.rs:2'),
        new RustMarker('route:GET /b', RustStatus::Partial, 'rust/src/b.rs:5'),
        new RustMarker('route:GET /b', RustStatus::Done, 'rust/src/b.rs:9'),
        new RustMarker('route:GET /c', RustStatus::Partial, 'rust/src/c.rs:1'),
        new RustMarker('route:GET /c', RustStatus::Partial, 'rust/src/c.rs:2'),
        new RustMarker('route:GET /typo', RustStatus::Done, 'rust/src/c.rs:3'),
    ], ['route:GET /a', 'route:GET /b', 'route:GET /c']);

    expect($statuses->unknown)->toBe(['rust/src/c.rs:3: route:GET /typo'])
        ->and($statuses->conflicts)->toBe([
            'route:GET /a' => ['rust/src/a.rs:1 (done)', 'rust/src/b.rs:2 (done)'],
            'route:GET /b' => ['rust/src/b.rs:5 (partial)', 'rust/src/b.rs:9 (done)'],
        ]);
});

test('the share of items Rust implements counts a partial item half', function () {
    $items = [
        InventoryItem::make('route', 'GET /a', 'routes/web.php:1'),
        InventoryItem::make('route', 'GET /b', 'routes/web.php:2'),
        InventoryItem::make('route', 'GET /c', 'routes/web.php:3'),
        InventoryItem::make('route', 'GET /d', 'routes/web.php:4'),
    ];
    $statuses = RustStatuses::resolve([
        new RustMarker('route:GET /a', RustStatus::Done, 'rust/src/a.rs:1'),
        new RustMarker('route:GET /b', RustStatus::Partial, 'rust/src/a.rs:2'),
    ], array_map(fn (InventoryItem $item): string => $item->id, $items));

    expect($statuses->share($items))->toBe(0.375)
        ->and($statuses->share([]))->toBe(0.0);
});
