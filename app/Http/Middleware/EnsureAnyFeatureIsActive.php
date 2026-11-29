<?php

namespace App\Http\Middleware;

use Closure;
use Illuminate\Http\Request;
use Laravel\Pennant\Feature;
use Symfony\Component\HttpFoundation\Response;

/**
 * Lets a request through when the user has at least one of the given Pennant
 * flags, and answers 404 otherwise, like Pennant's EnsureFeaturesAreActive
 * does here (see AppServiceProvider). That one needs every flag it is given;
 * this one is for routes that two features share.
 */
class EnsureAnyFeatureIsActive
{
    /**
     * The middleware string for a route that any of these flags opens.
     */
    public static function using(string ...$features): string
    {
        return static::class.':'.implode(',', $features);
    }

    /**
     * @param  Closure(Request): (Response)  $next
     */
    public function handle(Request $request, Closure $next, string ...$features): Response
    {
        abort_unless(Feature::someAreActive($features), 404);

        return $next($request);
    }
}
