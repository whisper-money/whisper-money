<?php

use App\Enums\WidgetHeight;
use App\Enums\WidgetWidth;
use App\Services\Widgets\WidgetRenderer;

/**
 * render_widget draws a widget at the pixel size of its desktop dashboard
 * cell and of its cell on a phone, which WidgetRenderer works out from the
 * grid's measures. Those live
 * in the stylesheet and the grid's classes: this reads them, so a change to
 * the dashboard's layout fails here until the renderer follows, instead of
 * the diagnostics quietly measuring a cell nobody sees.
 */
function dashboardSource(string $path): string
{
    return (string) file_get_contents(__DIR__.'/../../../'.$path);
}

it('sizes each cell as the desktop dashboard grid does', function (WidgetWidth $width, WidgetHeight $height, int $widthPx, ?int $heightPx) {
    $renderer = (new ReflectionClass(WidgetRenderer::class))->newInstanceWithoutConstructor();

    expect($renderer->cellSize($width, $height))->toBe(['width' => $widthPx, 'height' => $heightPx]);
})->with([
    'a third, medium' => [WidgetWidth::OneThird, WidgetHeight::Medium, 395, 256],
    'a half, large' => [WidgetWidth::Half, WidgetHeight::Large, 604, 536],
    'the full row, auto' => [WidgetWidth::Full, WidgetHeight::Auto, 1232, null],
]);

it('sizes the phone cell as the phone dashboard does: the whole row, never under its height', function (WidgetHeight $height, ?int $minHeightPx) {
    $renderer = (new ReflectionClass(WidgetRenderer::class))->newInstanceWithoutConstructor();

    expect($renderer->phoneCellSize($height))->toBe(['width' => 342, 'height' => null, 'min_height' => $minHeightPx])
        ->and(WidgetRenderer::PHONE_CELL_WIDTH)->toBe(342);
})->with([
    'medium' => [WidgetHeight::Medium, 256],
    'large' => [WidgetHeight::Large, 536],
    'auto' => [WidgetHeight::Auto, null],
]);

it('works from the measures the dashboard is laid out with', function () {
    expect(dashboardSource('resources/css/theme.css'))->toContain('--container-page: 80rem;')
        ->and(dashboardSource('resources/js/pages/dashboard.tsx'))->toContain('<div className="space-y-6 p-6">')
        ->and(dashboardSource('resources/js/components/dashboard/custom-dashboards/grid-layout.ts'))->toContain(
            "'@container grid grid-cols-12 grid-flow-dense auto-rows-auto gap-6'",
            "'1/3': 'col-span-12 @2xl:col-span-6 @4xl:col-span-4'",
            "'1/2': 'col-span-12 @2xl:col-span-6'",
            "m: 'min-h-64 @2xl:contain-size'",
            "l: 'min-h-[33.5rem] @2xl:contain-size'",
        )
        // A 390px phone is under the mobile breakpoint, and its 342px grid
        // under @2xl (42rem): every widget spans the row and grows.
        ->and(dashboardSource('resources/js/hooks/use-mobile.tsx'))->toContain('const MOBILE_BREAKPOINT = 768;')
        ->and(dashboardSource('resources/js/widgets/runtime/user-widget-frame.tsx'))->toContain("isCompact: isMobile || size.width === '1/3'");
});
