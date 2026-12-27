<?php

/*
 * Writes `content.json`, the copy of the public marketing pages the Rust port
 * serves, from `App\Support\Marketing\MarketingContent`. Run it from the
 * repository root whenever that class changes:
 *
 *     php rust/resources/marketing/export.php
 */

use Illuminate\Contracts\Console\Kernel;
use Tests\Support\Parity\MarketingContentExport;

require __DIR__.'/../../../vendor/autoload.php';
$app = require __DIR__.'/../../../bootstrap/app.php';
$app->make(Kernel::class)->bootstrap();

file_put_contents(base_path(MarketingContentExport::PATH), MarketingContentExport::json());
