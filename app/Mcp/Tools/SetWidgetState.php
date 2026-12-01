<?php

namespace App\Mcp\Tools;

use App\Mcp\Tools\Concerns\GuardsCustomDashboards;
use App\Mcp\Tools\Concerns\PresentsWidgets;
use App\Models\User;
use App\Services\Widgets\InvalidWidget;
use App\Services\Widgets\WidgetDefinitionService;
use App\Services\Widgets\WidgetStateSchema;
use Illuminate\Contracts\JsonSchema\JsonSchema;
use Laravel\Mcp\Request;
use Laravel\Mcp\Response;
use Laravel\Mcp\Server\Attributes\Description;
use Laravel\Mcp\Server\Tools\Annotations\IsDestructive;
use Laravel\Mcp\Server\Tools\Annotations\IsIdempotent;

/**
 * Writes the state a widget's manifest declares, the same the user writes
 * from the widget on the dashboard (useWidgetState). It is the user's data,
 * not the widget's code: no revision is saved.
 */
#[IsDestructive]
#[IsIdempotent]
#[Description('Write state keys a widget\'s manifest declares (the values the user sets from the widget), checked against their types. Keys left out stay as they are. Saves no revision.')]
class SetWidgetState extends WriteTool
{
    use GuardsCustomDashboards, PresentsWidgets;

    /**
     * @return array<string, mixed>
     */
    public function schema(JsonSchema $schema): array
    {
        return [
            'widget_id' => $schema->string()->description('Id of the widget, from list_dashboards or create_widget.')->required(),
            'values' => $schema->object()->description('The new value of each state key to write, by key, e.g. { "skippedMonths": ["2026-08"] }. Each key must be one the manifest\'s state declares, and its value of the declared type; the whole state stays under '.WidgetStateSchema::MaxBytes.' bytes of JSON. get_widget gives the current values.')->required(),
        ];
    }

    protected function write(Request $request, User $user): Response
    {
        $widget = $this->widgetOfUser($request, $user);

        $validated = $request->validate([
            'values' => ['required', 'array', 'min:1'],
        ], [
            'values.required' => 'Pass values: the state keys to write, each with its new value.',
            'values.min' => 'Pass values: the state keys to write, each with its new value.',
        ]);

        try {
            $widget = app(WidgetDefinitionService::class)->setState($widget, $validated['values']);
        } catch (InvalidWidget $exception) {
            return $this->invalidWidget($exception);
        }

        return $this->json([
            'saved' => true,
            'widget_id' => $widget->id,
            'state' => $this->presentState($widget),
            'next' => 'Every dashboard the widget is on draws these values the next time it loads.',
        ]);
    }
}
