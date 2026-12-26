<?php

it('runs every file of rust/tests/: each is a module of one of its test binaries', function () {
    $directory = dirname(__DIR__, 3).'/rust/tests';
    $files = array_map(
        fn (string $path): string => substr($path, strlen($directory) + 1),
        [...glob("{$directory}/*.rs"), ...glob("{$directory}/*/{main,mod}.rs", GLOB_BRACE)],
    );
    $suites = implode("\n", array_map(file_get_contents(...), glob("{$directory}/suites/*.rs")));
    preg_match_all('/^#\[path = "\.\.\/(.+)"\]$/m', $suites, $declared);

    expect(array_values(array_diff($files, $declared[1])))->toBe([], 'Add these to a suite of rust/tests/suites/.')
        ->and(array_keys(array_filter(array_count_values($declared[1]), fn (int $times): bool => $times > 1)))
        ->toBe(['support/mod.rs']);
});
