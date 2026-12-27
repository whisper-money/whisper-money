<?php

use Tests\Support\Parity\MarketingContentExport;

test('the Rust port carries the marketing copy as it stands', function () {
    expect(file_get_contents(base_path(MarketingContentExport::PATH)))
        ->toBe(MarketingContentExport::json(), 'Run `php rust/resources/marketing/export.php` after changing MarketingContent.');
});
