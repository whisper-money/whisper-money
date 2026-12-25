<?php

use App\Exceptions\Banking\EnableBankingAppAuthenticationException;
use App\Http\ApiV1\ErrorRenderer;
use App\Http\Controllers\Api\V1\OpenApiController;
use App\Http\Middleware\ApiV1\AuthenticateApiRequest;
use App\Http\Middleware\ApiV1\EnsureApiAccess;
use App\Http\Middleware\ApiV1\HandleIdempotencyKey;
use App\Http\Middleware\ApiV1\RecordApiRequest;
use App\Http\Middleware\ApiV1\ThrottleApiRequestsByIp;
use App\Http\Middleware\BlockSharedAccountActions;
use App\Http\Middleware\DenyFraming;
use App\Http\Middleware\EnsureOnboardingComplete;
use App\Http\Middleware\EnsureOpenBankingConfigured;
use App\Http\Middleware\EnsureUserIsAdmin;
use App\Http\Middleware\EnsureUserIsSubscribed;
use App\Http\Middleware\HandleAppearance;
use App\Http\Middleware\HandleInertiaRequests;
use App\Http\Middleware\SetLocale;
use App\Http\Middleware\SetSentryUser;
use App\Http\Middleware\SyncBanksOnAppOpen;
use App\Http\Middleware\TrackLastActiveAt;
use App\Jobs\SyncBankingConnectionJob;
use App\Services\AuthEntryPointService;
use Illuminate\Cache\RateLimiting\Limit;
use Illuminate\Foundation\Application;
use Illuminate\Foundation\Configuration\Exceptions;
use Illuminate\Foundation\Configuration\Middleware;
use Illuminate\Http\Middleware\AddLinkHeadersForPreloadedAssets;
use Illuminate\Http\Request;
use Illuminate\Queue\MaxAttemptsExceededException;
use Illuminate\Routing\Middleware\SubstituteBindings;
use Illuminate\Support\Facades\Route;
use Laravel\Sanctum\Http\Middleware\CheckAbilities;
use Laravel\Sanctum\Http\Middleware\CheckForAnyAbility;
use League\OAuth2\Server\Exception\OAuthServerException;
use Sentry\Laravel\Integration;

return Application::configure(basePath: dirname(__DIR__))
    ->withRouting(
        web: __DIR__.'/../routes/web.php',
        api: __DIR__.'/../routes/api.php',
        commands: __DIR__.'/../routes/console.php',
        health: '/up',
        // The public API: stateless, bearer-only, outside the `web` group the
        // internal `/api/*` routes run under. Its OpenAPI spec is public, so
        // it stays out of the `api-v1` group and its bearer auth, throttled
        // per IP instead.
        then: function (): void {
            Route::get('api/v1/openapi.json', OpenApiController::class)
                ->middleware('throttle:60,1')
                ->name('api.v1.openapi');

            Route::middleware('api-v1')
                ->prefix('api/v1')
                ->name('api.v1.')
                ->group(base_path('routes/api-v1.php'));
        },
    )
    ->withMiddleware(function (Middleware $middleware): void {
        $middleware->redirectGuestsTo(fn (Request $request) => app(AuthEntryPointService::class)->guestRedirectRoute($request));

        $middleware->encryptCookies(except: ['appearance', 'sidebar_state', 'chart-color-scheme']);

        $trustedProxies = env('TRUSTED_PROXIES');

        $middleware->trustProxies(
            at: is_string($trustedProxies) ? array_map('trim', explode(',', $trustedProxies)) : '*',
            headers: Request::HEADER_X_FORWARDED_FOR
                | Request::HEADER_X_FORWARDED_HOST
                | Request::HEADER_X_FORWARDED_PORT
                | Request::HEADER_X_FORWARDED_PROTO
        );

        $middleware->web(append: [
            HandleAppearance::class,
            SetLocale::class,
            SetSentryUser::class,
            HandleInertiaRequests::class,
            AddLinkHeadersForPreloadedAssets::class,
            TrackLastActiveAt::class,
            SyncBanksOnAppOpen::class,
            BlockSharedAccountActions::class.':auto',
        ]);

        // The per-IP throttle caps anonymous floods before any token lookup.
        // Then authenticate, so every later step (metric, per-user throttle,
        // plan gate, per-user idempotency cache) knows the caller. The per-user
        // throttle sits ahead of the plan gate, so a refused account is capped
        // too, and inside the metric, so its 429s are recorded.
        $middleware->group('api-v1', [
            ThrottleApiRequestsByIp::class,
            AuthenticateApiRequest::class,
            RecordApiRequest::class,
            'throttle:api-v1',
            EnsureApiAccess::class,
            HandleIdempotencyKey::class,
            SubstituteBindings::class,
        ]);

        $middleware->alias([
            'admin' => EnsureUserIsAdmin::class,
            'subscribed' => EnsureUserIsSubscribed::class,
            'onboarded' => EnsureOnboardingComplete::class,
            'open-banking' => EnsureOpenBankingConfigured::class,
            'block-demo' => BlockSharedAccountActions::class.':demo',
            'block-shared' => BlockSharedAccountActions::class,
            'deny-framing' => DenyFraming::class,
            'abilities' => CheckAbilities::class,
            'ability' => CheckForAnyAbility::class,
        ]);
    })
    ->withExceptions(function (Exceptions $exceptions): void {
        Integration::handles($exceptions);

        $exceptions->dontReportWhen(fn (Throwable $e): bool => $e instanceof MaxAttemptsExceededException
            && $e->job?->resolveName() === SyncBankingConnectionJob::class);

        $exceptions->dontReportWhen(fn (Throwable $e): bool => $e instanceof OAuthServerException
            && $e->getHttpStatusCode() < 500);

        // Every Enable Banking connection hits it on every cycle while our
        // credentials are rejected: one event an hour says as much as hundreds.
        // Keyed by status and endpoint, so one stray refusal does not hide a
        // different one for the rest of the hour.
        $exceptions->throttle(fn (EnableBankingAppAuthenticationException $e): Limit => Limit::perHour(1)
            ->by("enablebanking-app-auth:{$e->statusCode}:{$e->operation}"));

        // `/api/v1` always answers JSON, through a single renderer (see
        // ErrorRenderer); validation keeps Laravel's standard 422 body.
        $exceptions->shouldRenderJsonWhen(fn (Request $request): bool => ErrorRenderer::handles($request) || $request->expectsJson());

        $exceptions->render(fn (Throwable $e, Request $request) => ErrorRenderer::handles($request)
            ? app(ErrorRenderer::class)->render($e)
            : null);
    })->create();
