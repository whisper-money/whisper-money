<?php

namespace App\Http\Controllers;

use App\Enums\OAuthScope;
use App\Services\AiConnector\ConnectorNotice;
use App\Services\ConnectedApps;
use Illuminate\Http\JsonResponse;
use Illuminate\Http\Request;
use Illuminate\Http\Response;

/**
 * What the dashboard's AI Connector notice asks the server for once drawn.
 * Neither action checks the flag: switching it off must not strand someone
 * halfway through connecting.
 */
class AiConnectorNoticeController extends Controller
{
    public function __construct(private ConnectorNotice $notice) {}

    /**
     * Polled while the user connects an assistant in another tab. `app` is
     * the latest connected app when it is one we can vouch for, so the screen
     * never names an assistant after whatever its registrant called it.
     */
    public function status(Request $request, ConnectedApps $connectedApps): JsonResponse
    {
        if (! $this->notice->hasConnected($request->user())) {
            return response()->json(['connected' => false, 'app' => null]);
        }

        $latest = $connectedApps->for($request->user(), OAuthScope::Mcp)[0] ?? null;

        return response()->json([
            'connected' => true,
            'app' => ($latest['verified'] ?? false) ? $latest['name'] : null,
        ]);
    }

    /**
     * "Not interested": for good, and on every device.
     */
    public function dismiss(Request $request): Response
    {
        $this->notice->dismiss($request->user());

        return response()->noContent();
    }
}
