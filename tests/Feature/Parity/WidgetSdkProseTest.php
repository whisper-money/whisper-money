<?php

declare(strict_types=1);

use App\Services\Widgets\WidgetSdkReference;

/**
 * Rust's get_widget_sdk answers from a copy of the prose here, and nothing
 * else would notice one of the two changing without the other.
 */
it('tells an assistant the same about widgets from both backends', function (): void {
    $rust = json_decode((string) file_get_contents(base_path('rust/resources/mcp/widget-sdk.json')), true, flags: JSON_THROW_ON_ERROR);
    $php = json_decode((string) json_encode(app(WidgetSdkReference::class)->toArray()), true);

    foreach (['rules', 'manifest', 'source', 'component_docs', 'responsive_example'] as $section) {
        expect($php[$section])->toBe($rust[$section]);
    }
});
