<?php

use App\Actions\CreateDefaultCategories;

/**
 * The Rust port of CreateDefaultCategories seeds new users from a JSON copy of the PHP
 * action's default category trees (`rust/src/actions/default_categories.json`), so a category
 * renamed, added or moved here has to reach that file too.
 */
test('the Rust app\'s default categories are the PHP action\'s', function (): void {
    $path = dirname(__DIR__, 3).'/rust/src/actions/default_categories.json';
    $expected = json_encode([
        'en' => CreateDefaultCategories::getDefaultCategories('en'),
        'es' => CreateDefaultCategories::getDefaultCategories('es'),
    ], JSON_PRETTY_PRINT | JSON_UNESCAPED_UNICODE | JSON_UNESCAPED_SLASHES | JSON_THROW_ON_ERROR)."\n";

    if (getenv('REFRESH_RUST_DEFAULT_CATEGORIES') === '1') {
        file_put_contents($path, $expected);
    }

    expect(file_get_contents($path))->toBe(
        $expected,
        "rust/src/actions/default_categories.json differs from CreateDefaultCategories. Regenerate it:\n"
        .'  REFRESH_RUST_DEFAULT_CATEGORIES=1 php artisan test tests/Unit/Actions/DefaultCategoriesRustDataTest.php',
    );
});
