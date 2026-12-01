<?php

namespace App\Http\Controllers\Widgets;

use App\Http\Controllers\Controller;
use App\Http\Requests\Widgets\UpdateWidgetStateRequest;
use App\Models\WidgetDefinition;
use App\Services\Widgets\InvalidWidget;
use App\Services\Widgets\WidgetDefinitionService;
use Illuminate\Foundation\Auth\Access\AuthorizesRequests;
use Illuminate\Http\JsonResponse;

/**
 * Writes one state key of a user widget, from the widget on the dashboard
 * (`useWidgetState`). The page has already drawn the new value; it only
 * needs to hear when the write was refused, to take it back.
 */
class WidgetStateController extends Controller
{
    use AuthorizesRequests;

    public function __construct(private WidgetDefinitionService $widgets) {}

    public function update(UpdateWidgetStateRequest $request, WidgetDefinition $widget): JsonResponse
    {
        $this->authorize('writeState', $widget);

        $key = $request->key();

        try {
            $widget = $this->widgets->setState($widget, [$key => $request->value()]);
        } catch (InvalidWidget $exception) {
            throw $exception->toValidationException('value');
        }

        return response()->json([
            'key' => $key,
            'value' => $widget->stateValues()[$key],
            'updated_at' => $widget->state[$key]['updated_at'] ?? null,
        ]);
    }
}
