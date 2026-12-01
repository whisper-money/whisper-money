<?php

namespace App\Http\Controllers\Widgets;

use App\Enums\WidgetOrigin;
use App\Http\Controllers\Controller;
use App\Http\Requests\Widgets\LoadLazyWidgetDataRequest;
use App\Http\Requests\Widgets\WidgetDataRequest;
use App\Models\Dashboard;
use App\Models\WidgetDefinition;
use App\Services\Widgets\Gateway\WidgetDataGateway;
use App\Services\Widgets\WidgetDefinitionService;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\JsonResponse;

/**
 * The data user widgets read, resolved server side from their saved
 * manifests as the signed-in user ({@see WidgetDataGateway}).
 * Each call answers with the status and body `/api/v1` would give it, so one
 * failing call does not take the others down. Off the paid plan nothing is
 * served (403): the dashboard draws placeholders instead. The calls a
 * manifest marks lazy are left out, and read one at a time when the widget
 * loads them.
 */
class WidgetDataController extends Controller
{
    use AuthorizesRequests;

    public function __construct(private WidgetDefinitionService $widgets) {}

    /**
     * One widget's data, by the keys of its manifest's `data`.
     */
    public function show(WidgetDataRequest $request, WidgetDefinition $widget): JsonResponse
    {
        $this->authorize('readData', $widget);

        $data = $this->widgets->data($request->user(), [$widget], $request->variables(), WidgetOrigin::Web);

        return response()->json(['revision' => $widget->revision, 'data' => $data[$widget->id]]);
    }

    /**
     * The data of every user widget on $dashboard, by widget id, in one go.
     */
    public function dashboard(WidgetDataRequest $request, Dashboard $dashboard): JsonResponse
    {
        $this->authorize('readWidgetData', $dashboard);

        $widgets = WidgetDefinition::query()
            ->onDashboard($dashboard)
            ->get();

        $data = $this->widgets->data($request->user(), $widgets, $request->variables(), WidgetOrigin::Web);

        return response()->json([
            'widgets' => $widgets->mapWithKeys(fn (WidgetDefinition $widget): array => [$widget->id => [
                'revision' => $widget->revision,
                'data' => $data[$widget->id],
            ]])->all(),
        ]);
    }

    /**
     * One lazy call of a widget, loaded by the widget itself, with the
     * params it passes merged over the manifest's: answered like the others,
     * as `/api/v1` would. Params the endpoint does not take are refused (422).
     */
    public function lazy(LoadLazyWidgetDataRequest $request, WidgetDefinition $widget, string $key): JsonResponse
    {
        $this->authorize('readData', $widget);

        $answer = $this->widgets->loadLazy($request->user(), $widget, $key, $request->overrides(), $request->variables());

        return response()->json(['revision' => $widget->revision, 'key' => $key, ...$answer]);
    }
}
