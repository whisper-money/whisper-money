<?php

use App\Services\Parity\Inventory\Rust\InvalidRustMarkersException;
use App\Services\Parity\Inventory\Rust\RustMarker;
use App\Services\Parity\Inventory\Rust\RustMarkerScanner;
use App\Services\Parity\Inventory\Rust\RustStatuses;

const RUST_MARKER_FIXTURES = 'tests/Fixtures/Parity/Rust';

test('reads the markers of every .rs file, pointing each at the code below it', function () {
    $markers = app(RustMarkerScanner::class)->scan(RUST_MARKER_FIXTURES.'/valid');

    expect(array_map(fn (RustMarker $marker): array => [$marker->id, $marker->status, $marker->ref], $markers))->toBe([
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
        ]);

        return;
    }

    $this->fail('The malformed markers were accepted.');
});

test('a missing directory has no markers', function () {
    expect(app(RustMarkerScanner::class)->scan(RUST_MARKER_FIXTURES.'/missing'))->toBe([]);
});

test('an item with several markers takes the best status, and its first marker of that status as ref', function () {
    $statuses = RustStatuses::resolve([
        new RustMarker('route:GET /a', 'partial', 'rust/src/a.rs:1'),
        new RustMarker('route:GET /a', 'done', 'rust/src/a.rs:9'),
        new RustMarker('route:GET /a', 'partial', 'rust/src/b.rs:3'),
        new RustMarker('job:B', 'partial', 'rust/src/b.rs:7'),
    ], ['route:GET /a', 'job:B', 'job:C']);

    expect($statuses->byId)->toBe([
        'job:B' => ['rust_status' => 'partial', 'rust_ref' => 'rust/src/b.rs:7'],
        'route:GET /a' => ['rust_status' => 'done', 'rust_ref' => 'rust/src/a.rs:9'],
    ])->and($statuses->unknown)->toBe([])
        ->and($statuses->duplicates)->toBe([]);
});

test('reports markers of ids the inventory has not, and ids marked done twice', function () {
    $statuses = RustStatuses::resolve([
        new RustMarker('route:GET /a', 'done', 'rust/src/a.rs:1'),
        new RustMarker('route:GET /a', 'done', 'rust/src/b.rs:2'),
        new RustMarker('route:GET /typo', 'done', 'rust/src/c.rs:3'),
    ], ['route:GET /a']);

    expect($statuses->unknown)->toBe(['rust/src/c.rs:3: route:GET /typo'])
        ->and($statuses->duplicates)->toBe(['route:GET /a' => ['rust/src/a.rs:1', 'rust/src/b.rs:2']])
        ->and($statuses->byId['route:GET /a']['rust_ref'])->toBe('rust/src/a.rs:1');
});
