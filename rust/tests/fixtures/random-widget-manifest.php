<?php

/*
 * Random widget manifests, valid most of the time and now and then broken in one of the ways
 * `ManifestValidator` looks at, for the fixtures that check it: required by
 * `widget-manifests-by-php.php` and `widget-revisions-by-php.php`, which define `$pick` and
 * `$maybe` first. It defines `$manifest(string $name): array`.
 */

use App\Services\Widgets\Gateway\EndpointRegistry;

$widths = ['1/3', '1/2', '1/1'];
$heights = ['m', 'l', 'a'];
$endpoints = array_keys(app(EndpointRegistry::class)->all());
$junk = fn () => $pick([null, '', '   ', 7, 1.5, true, false, [], ['x'], ['a' => 'b'], 'text']);
$subset = function (array $from) use ($pick): array {
    $picked = array_values(array_filter($from, fn () => mt_rand(0, 1) === 1));

    return $picked === [] ? [$pick($from)] : $picked;
};

/** A data call of a registered endpoint, with parameters it takes, or one that goes wrong. */
$call = function () use ($pick, $maybe, $endpoints, $junk): mixed {
    if ($maybe(2)) {
        return $junk();
    }
    $endpoint = $maybe(95) ? $pick($endpoints) : $pick(['POST /accounts', 'GET /nothing', 'accounts', 'get /accounts', 'GET  /accounts', 7, "GET /accounts\n", "GET /accounts\u{a0}x", "GET /accounts\u{2003}"]);
    $call = $maybe(99) ? ['endpoint' => $endpoint] : [];
    $params = [];
    preg_match_all('/\{(\w+)\}/', is_string($endpoint) ? $endpoint : '', $path);
    foreach ($path[1] as $name) {
        if ($maybe(90)) {
            $params[$name] = (string) Str::uuid();
        }
    }
    if ($maybe(30)) {
        $params[$pick(['from', 'to', 'space', 'limit', 'label_ids', 'group_by', 'metrics', 'nothing', 'starting_after', 'granularity'])] = $pick([
            '{{range.from}}', '{{ range.to }}', "{{\u{a0}range.to}}", "{{range.from\n}}", '{{range.until}}', 'x {{a}} {{range.from}}', 10, true, 1.5, null, ['a', 'b'], [1, '{{nope}}'], ['k' => 'v'], [['nested']], '2026-01-01',
        ]);
    }
    if ($params !== [] || $maybe(10)) {
        $call['params'] = $maybe(98) ? $params : $junk();
    }
    if ($maybe(15)) {
        $call['paginate'] = $maybe(85) ? 'all' : $junk();
    }
    if ($maybe(15)) {
        $call['lazy'] = $maybe(85) ? $pick([true, false]) : $junk();
    }
    if ($maybe(2)) {
        $call['cache'] = true;
    }

    return $call;
};

/** A manifest, valid most of the time, broken now and then in one of the ways the validator looks at. */
$manifest = function (string $name) use ($pick, $maybe, $widths, $heights, $subset, $call, $junk): array {
    $size = ['width' => $maybe(98) ? $pick($widths) : $pick(['1/4', $junk()]), 'height' => $maybe(98) ? $pick($heights) : $pick(['xl', $junk()])];
    if ($maybe(40)) {
        $size['allowed_widths'] = $maybe(94) ? ($maybe(85) ? array_values(array_unique([$size['width'], ...$subset($widths)], SORT_REGULAR)) : $subset($widths)) : $pick([[], ['1/3', '1/3'], ['a' => '1/2'], '1/3', ['1/4']]);
    }
    if ($maybe(30)) {
        $size['allowed_heights'] = $maybe(94) ? array_values(array_unique([$size['height'], ...$subset($heights)], SORT_REGULAR)) : $pick([[], ['m', 'm'], 'm', ['xl']]);
    }
    if ($maybe(3)) {
        $size['depth'] = 1;
    }
    $data = [];
    foreach (range(1, $maybe(5) ? 21 : mt_rand(1, 3)) as $index) {
        $data[$maybe(97) ? $pick(['accounts', 'spending', 'rows', 'totals', '$net', '_cache']).$index : $pick(['default', '1bad', 'my-key', 'the key', '0', "trail\n", "trail\n\n"])] = $call();
    }
    $manifest = [
        ...($maybe(97) ? ['name' => $maybe(98) ? $name : $pick([str_repeat('n', 81), $junk()])] : []),
        ...($maybe(98) ? ['size' => $maybe(97) ? $size : $junk()] : []),
        ...($maybe(98) ? ['data' => $maybe(97) ? $data : $pick([[], 'GET /accounts', [1, 2]])] : []),
    ];
    if ($maybe(25)) {
        $manifest['frame'] = $maybe(80) ? $pick(['card', 'none']) : $pick(['box', 1, null]);
    }
    if ($maybe(35)) {
        $state = [];
        foreach (range(1, $maybe(5) ? 21 : mt_rand(1, 3)) as $index) {
            $type = $maybe(96) ? $pick(['string', 'number', 'boolean', 'array', 'record']) : $pick(['date', 1, null]);
            $declaration = ['type' => $type];
            if (in_array($type, ['array', 'record'], true) ? $maybe(92) : $maybe(5)) {
                $declaration['of'] = $maybe(92) ? $pick(['string', 'number', 'boolean']) : 'date';
            }
            if ($maybe(40)) {
                $declaration['default'] = $pick(['', 'x', 0, 2.5, true, [], ['a'], [1, 2], ['k' => 1], (object) [], str_repeat('é', 3000), null]);
            }
            if ($maybe(3)) {
                $declaration['label'] = 'x';
            }
            $state[$maybe(97) ? $pick(['note', 'months', 'shown', 'rent']).$index : $pick(['class', '9lives', "kept\n"])] = $maybe(95) ? $declaration : $junk();
        }
        $manifest['state'] = $maybe(97) ? $state : $junk();
    }
    if ($maybe(5)) {
        $manifest['description'] = 'kept out';
    }

    return $manifest;
};
