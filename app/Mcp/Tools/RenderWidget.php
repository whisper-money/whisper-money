<?php

namespace App\Mcp\Tools;

use App\Enums\WidgetDevice;
use App\Enums\WidgetHeight;
use App\Enums\WidgetWidth;
use App\Mcp\Tools\Concerns\GuardsCustomDashboards;
use App\Mcp\Tools\Concerns\PresentsWidgets;
use App\Models\User;
use App\Services\Widgets\WidgetRenderer;
use App\Services\Widgets\WidgetRenderUnavailable;
use Illuminate\Contracts\JsonSchema\JsonSchema;
use Illuminate\Validation\Rule;
use Laravel\Mcp\Request;
use Laravel\Mcp\Response;
use Laravel\Mcp\Server\Attributes\Description;
use Laravel\Mcp\Server\Tools\Annotations\IsIdempotent;
use Laravel\Mcp\Server\Tools\Annotations\IsReadOnly;

/**
 * Lets the agent that wrote a widget see it: drawn in a headless browser with
 * the user's data in its desktop dashboard cell and on a phone
 * ({@see WidgetRenderer}), it answers with the markup and the layout problems
 * measured on each. Both by default, so the phone is never forgotten. With
 * open_dialogs it also draws every Dialog of the widget open, so the agent
 * can check what it put in one before the user opens it.
 */
#[IsReadOnly]
#[IsIdempotent]
#[Description('Draw a user\'s widget with their data on the desktop dashboard and a phone, its dialogs open if asked, and get each one\'s HTML, layout problems (cut-off text, overflow, empty charts) and errors.')]
class RenderWidget extends McpTool
{
    use GuardsCustomDashboards, PresentsWidgets;

    private const array THEMES = ['light', 'dark'];

    private const string BOTH_DEVICES = 'both';

    private const string PHONE_HINT = 'On the phone the widget is one narrow column: stack and wrap what sits side by side in the base classes (flex-col, flex-wrap) and widen it with @xl:, drop fixed widths and min-widths, and show less where isCompact is true.';

    /**
     * @return array<string, mixed>
     */
    public function schema(JsonSchema $schema): array
    {
        return [
            'widget_id' => $schema->string()->description('Id of the widget, from create_widget, update_widget or list_dashboards.')->required(),
            'device' => $schema->string()->enum($this->deviceChoices())
                ->description('Where to draw it: "desktop" (its cell on the desktop grid), "phone" (one column, '.WidgetRenderer::PHONE_CELL_WIDTH.'px wide, isCompact true, as tall as its content but never under its height) or "both", the default. Review both.'),
            'theme' => $schema->string()->enum(self::THEMES)->description('Color mode to draw it in. Defaults to light; check dark too.'),
            'width' => $schema->string()->enum(WidgetWidth::values())
                ->description('Width of the desktop cell to draw it in; on a phone every widget takes the whole row. Defaults to the manifest\'s size.width; pass another of its allowed_widths to check it there.'),
            'height' => $schema->string()->enum(WidgetHeight::values())
                ->description('Height of the cell (on a phone, the least it is). Defaults to the manifest\'s size.height.'),
            'open_dialogs' => $schema->boolean()
                ->description('Also draw every <Dialog> of the widget open, whatever its open prop says (the widget code is not changed and onOpenChange never runs), at its real size: the centred dialog at its sm, md or lg width on a desktop screen, the bottom drawer on the phone. Each device then gets a dialogs block: for each dialog its title, size, whether it is drawn as a dialog or a drawer, its box in px, the html of what the widget put in it, diagnostics, and the errors and console of that page. Lazy data loaded in the Dialog (from an effect or render) is drawn, answered with the manifest\'s params; tabs show their default tab. The cell is drawn as without it. Menus and popovers stay closed. Defaults to false.'),
        ];
    }

    protected function respond(Request $request, User $user): Response
    {
        $widget = $this->widgetOfUser($request, $user);

        $validated = $request->validate([
            'device' => ['nullable', Rule::in($this->deviceChoices())],
            'theme' => ['nullable', Rule::in(self::THEMES)],
            'width' => ['nullable', Rule::enum(WidgetWidth::class)],
            'height' => ['nullable', Rule::enum(WidgetHeight::class)],
            'open_dialogs' => ['nullable', 'boolean'],
        ]);

        try {
            $render = app(WidgetRenderer::class)->render(
                $user,
                $widget,
                $validated['theme'] ?? 'light',
                $this->devices($validated['device'] ?? self::BOTH_DEVICES),
                isset($validated['width']) ? WidgetWidth::from($validated['width']) : null,
                isset($validated['height']) ? WidgetHeight::from($validated['height']) : null,
                (bool) ($validated['open_dialogs'] ?? false),
            );
        } catch (WidgetRenderUnavailable $exception) {
            return Response::error($exception->getMessage());
        }

        $renders = array_map(fn (array $drawn): array => [
            'rendered' => $drawn['status'] === 'ready',
            ...$drawn,
            'errors' => $this->readableErrors($drawn['errors']),
            ...(isset($drawn['dialogs']) ? ['dialogs' => [
                ...$drawn['dialogs'],
                'errors' => $this->readableErrors($drawn['dialogs']['errors']),
            ]] : []),
        ], $render['renders']);

        return $this->json([
            'rendered' => array_all($renders, fn (array $drawn): bool => $drawn['rendered']),
            'widget_id' => $widget->id,
            'revision' => $widget->revision,
            'data_failures' => $render['data_failures'],
            'renders' => $renders,
            'next' => $this->next($render['data_failures'], $renders),
        ]);
    }

    /**
     * @param  list<array<string, mixed>>  $errors
     * @return list<array<string, mixed>>
     */
    private function readableErrors(array $errors): array
    {
        return array_map(fn (array $error): array => [
            ...$error,
            'stack' => $this->readableStack($error['stack'] ?? null),
            'componentStack' => $this->readableStack($error['componentStack'] ?? null),
        ], $errors);
    }

    /**
     * @return list<string>
     */
    private function deviceChoices(): array
    {
        return [...array_column(WidgetDevice::cases(), 'value'), self::BOTH_DEVICES];
    }

    /**
     * @return non-empty-list<WidgetDevice>
     */
    private function devices(string $choice): array
    {
        return $choice === self::BOTH_DEVICES ? WidgetDevice::cases() : [WidgetDevice::from($choice)];
    }

    /**
     * @param  list<mixed>  $dataFailures
     * @param  array<string, array{rendered: bool, errors: list<mixed>, diagnostics: list<mixed>, html_truncated: bool}>  $renders
     */
    private function next(array $dataFailures, array $renders): string
    {
        if ($dataFailures !== []) {
            return 'The dashboard draws an error in the widget\'s place for these calls (a lazy one, marked lazy: true, ends its load() in "error" instead): fix the data_failures in the manifest with update_widget, then render it again.';
        }

        if (($broken = $this->devicesWhere($renders, fn (array $drawn): bool => ! $drawn['rendered'])) !== '') {
            return "The widget did not draw on {$broken}: fix the errors with update_widget, then render it again.";
        }

        if (($failing = $this->devicesWhere($renders, fn (array $drawn): bool => $drawn['errors'] !== [])) !== '') {
            return "The widget drew but reported errors on {$failing}: fix them with update_widget, then render it again.";
        }

        return $this->layoutNext($renders).$this->dialogsNote($renders).$this->truncationNote($renders);
    }

    /**
     * What to do about the dialogs drawn open, when they were asked for.
     *
     * @param  array<string, array<string, mixed>>  $renders
     */
    private function dialogsNote(array $renders): string
    {
        $withDialogs = array_filter($renders, fn (array $drawn): bool => isset($drawn['dialogs']));

        if ($withDialogs === []) {
            return '';
        }

        if (($broken = $this->devicesWhere($withDialogs, fn (array $drawn): bool => $drawn['dialogs']['status'] !== 'ready' || $drawn['dialogs']['errors'] !== [])) !== '') {
            return " With its dialogs open the widget failed on {$broken}: read dialogs.errors, fix them with update_widget, then render it again.";
        }

        if (($none = $this->devicesWhere($withDialogs, fn (array $drawn): bool => $drawn['dialogs']['drawn'] === [])) !== '') {
            return " No Dialog was drawn on {$none}: the widget renders none (one inside a condition that is false is not drawn).";
        }

        if (($faulty = $this->devicesWhere($withDialogs, fn (array $drawn): bool => array_any($drawn['dialogs']['drawn'], fn (array $dialog): bool => $dialog['diagnostics'] !== []))) !== '') {
            return " Fix the diagnostics of the dialogs on {$faulty} that are not intended (kinds named after the cell mean the dialog there), then render it again.";
        }

        return ' Read each dialog\'s html too: it is what the user sees once they open it.';
    }

    /**
     * @param  array<string, array{diagnostics: list<mixed>}>  $renders
     */
    private function layoutNext(array $renders): string
    {
        if (($faulty = $this->devicesWhere($renders, fn (array $drawn): bool => $drawn['diagnostics'] !== [])) !== '') {
            return "Fix the diagnostics on {$faulty} that are not intended with update_widget, then render it again. Check the html reads right too."
                .(($renders[WidgetDevice::Phone->value]['diagnostics'] ?? []) !== [] ? ' '.self::PHONE_HINT : '');
        }

        if (count($renders) < count(WidgetDevice::cases())) {
            return 'No layout problems found here. Render it with device "both" before placing it: every widget is drawn on the desktop grid and on a phone.';
        }

        return 'No layout problems found on desktop or phone. Read both html to check texts and figures, try theme "dark" and the other allowed sizes, then place it with place_widget if it is not on a dashboard yet.';
    }

    /**
     * @param  array<string, array{html_truncated: bool}>  $renders
     */
    private function truncationNote(array $renders): string
    {
        $cut = $this->devicesWhere($renders, fn (array $drawn): bool => $drawn['html_truncated']
            || array_any($drawn['dialogs']['drawn'] ?? [], fn (array $dialog): bool => $dialog['html_truncated']));

        return $cut === '' ? '' : " The html of {$cut} was cut short: render one device at a time to read more of it.";
    }

    /**
     * The devices whose render passes $test, as "desktop and phone"; empty when none does.
     *
     * @param  array<string, array<string, mixed>>  $renders
     * @param  callable(array<string, mixed>): bool  $test
     */
    private function devicesWhere(array $renders, callable $test): string
    {
        return implode(' and ', array_keys(array_filter($renders, $test)));
    }
}
