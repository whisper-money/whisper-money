<?php

it('runs every file of rust/tests/: each is a module of its one test binary', function () {
    $directory = dirname(__DIR__, 3).'/rust/tests';
    $modules = array_map(
        fn (string $path): string => basename(is_dir($path) ? $path : substr($path, 0, -3)),
        [
            ...array_diff(glob("{$directory}/*.rs"), ["{$directory}/main.rs"]),
            ...array_map(dirname(...), glob("{$directory}/*/{main,mod}.rs", GLOB_BRACE)),
        ],
    );
    preg_match_all('/^mod (\w+);$/m', file_get_contents("{$directory}/main.rs"), $declared);

    expect($modules)->not->toBeEmpty()
        ->and(array_values(array_diff($modules, $declared[1])))->toBe([], 'Add `mod <name>;` to rust/tests/main.rs for these.');
});
