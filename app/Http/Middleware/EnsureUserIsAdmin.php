<?php

namespace App\Http\Middleware;

use App\Enums\IntegrationRequestStatus;
use App\Models\IntegrationRequest;
use Closure;
use Illuminate\Http\Request;
use Inertia\Inertia;
use Symfony\Component\HttpFoundation\Response;

class EnsureUserIsAdmin
{
    /**
     * 404 rather than 403, so /admin does not advertise its own existence to
     * everyone else.
     *
     * Every admin page's navigation shows how many integration requests wait
     * for review. It is shared here, behind the check, so no other request
     * runs the count; the closure keeps it out of partial reloads too.
     *
     * @param  Closure(Request): (Response)  $next
     */
    public function handle(Request $request, Closure $next): Response
    {
        abort_unless($request->user()?->isAdmin() ?? false, 404);

        Inertia::share(
            'pendingIntegrationRequestCount',
            fn (): int => IntegrationRequest::query()
                ->where('status', IntegrationRequestStatus::Pending)
                ->count(),
        );

        return $next($request);
    }
}
