<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Closure;
use Illuminate\Routing\RedirectController;
use Illuminate\Routing\Route;
use Illuminate\Routing\Router;
use Illuminate\Routing\ViewController;
use ReflectionFunction;
use ReflectionFunctionAbstract;
use ReflectionMethod;

/**
 * Every HTTP route the app answers. Like `route:list --except-vendor`, routes
 * registered by packages are left out, except those of the packages the app
 * is built on (auth, OAuth, MCP, billing, the health check), which are kept
 * and carry their package in `vendor`.
 */
class RouteCollector implements Collector
{
    /** Packages whose routes are part of the app's surface. */
    private const array KEPT_PACKAGES = [
        'laravel/cashier',
        'laravel/fortify',
        'laravel/mcp',
        'laravel/passport',
    ];

    /** Framework routes the app relies on, by URI. */
    private const array KEPT_FRAMEWORK_URIS = ['up'];

    public function __construct(
        private Router $router,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'route';
    }

    public function collect(): iterable
    {
        foreach ($this->router->getRoutes()->getRoutes() as $route) {
            $handler = $this->handler($route);
            $package = $handler === null ? null : $this->sources->package((string) $handler->getFileName());

            if ($package !== null && ! $this->kept($package, $route)) {
                continue;
            }

            $methods = array_values(array_diff($route->methods(), ['HEAD'])) ?: ['HEAD'];
            $uri = '/'.ltrim($route->uri(), '/');

            yield InventoryItem::make($this->kind(), implode('|', $methods).' '.$uri, $this->source($route, $handler), [
                'methods' => $methods,
                'uri' => $uri,
                'domain' => $route->getDomain(),
                'name' => $route->getName(),
                'action' => ltrim($route->getActionName(), '\\'),
                'middleware' => $this->middleware($route),
                'vendor' => $package,
            ]);
        }
    }

    /**
     * The closure or controller method that answers $route, or null for the
     * framework's redirect and view routes, which belong to the route file.
     */
    private function handler(Route $route): ?ReflectionFunctionAbstract
    {
        $uses = $route->getAction('uses');

        if ($uses instanceof Closure) {
            return new ReflectionFunction($uses);
        }

        $controller = ltrim((string) $route->getControllerClass(), '\\');

        if ($controller === '' || in_array($controller, [RedirectController::class, ViewController::class], true)) {
            return null;
        }

        return new ReflectionMethod($controller, $route->getActionMethod() === $controller ? '__invoke' : $route->getActionMethod());
    }

    private function kept(string $package, Route $route): bool
    {
        return in_array($package, self::KEPT_PACKAGES, true)
            || ($package === 'laravel/framework' && in_array($route->uri(), self::KEPT_FRAMEWORK_URIS, true));
    }

    private function source(Route $route, ?ReflectionFunctionAbstract $handler): string
    {
        if ($handler !== null) {
            return $this->sources->of($handler);
        }

        return collect(glob(base_path('routes/*.php')) ?: [])
            ->map(fn (string $file): ?string => $this->sources->lineOf($this->sources->relative($file), "'{$route->uri()}'")
                ?? $this->sources->lineOf($this->sources->relative($file), "'/{$route->uri()}'"))
            ->filter()
            ->first() ?? 'routes';
    }

    /**
     * The middleware as the route declares it (aliases, groups, classes): the
     * aliases and groups are inventory items of their own.
     *
     * @return list<string>
     */
    private function middleware(Route $route): array
    {
        return array_values(array_map(
            fn (mixed $middleware): string => $middleware instanceof Closure ? 'Closure' : (string) $middleware,
            $route->gatherMiddleware(),
        ));
    }
}
