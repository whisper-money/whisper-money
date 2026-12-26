<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Routing\Router;
use Illuminate\Support\Str;
use ReflectionClass;

/**
 * The middleware aliases (`middleware:alias:<name>`) and groups
 * (`middleware:group:<name>`) routes refer to: the app's own from
 * `bootstrap/app.php` and the framework defaults it inherits.
 */
class MiddlewareCollector implements Collector
{
    private const string BOOTSTRAP_FILE = 'bootstrap/app.php';

    /**
     * Dev tooling that adds itself to groups only in some environments; left
     * out so the inventory reads the same wherever it is generated.
     */
    private const array DEV_ONLY = ['Laravel\\Boost\\'];

    public function __construct(
        private Router $router,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'middleware';
    }

    public function collect(): iterable
    {
        foreach ($this->router->getMiddleware() as $alias => $class) {
            yield InventoryItem::make($this->kind(), "alias:{$alias}", $this->aliasSource($alias, $class), ['class' => $class]);
        }

        foreach ($this->router->getMiddlewareGroups() as $group => $middleware) {
            yield InventoryItem::make($this->kind(), "group:{$group}", $this->groupSource($group), [
                'middleware' => array_values(array_filter(
                    $middleware,
                    fn (string $entry): bool => ! Str::startsWith($entry, self::DEV_ONLY),
                )),
            ]);
        }
    }

    /**
     * Where `bootstrap/app.php` declares the alias; a framework default points
     * at the middleware class it stands for.
     */
    private function aliasSource(string $alias, string $class): string
    {
        $class = Str::before($class, ':');

        return $this->sources->lineOf(self::BOOTSTRAP_FILE, "'{$alias}' =>")
            ?? (class_exists($class) ? $this->sources->of(new ReflectionClass($class)) : self::BOOTSTRAP_FILE.':1');
    }

    /**
     * Where `bootstrap/app.php` defines (`->group('api-v1'`) or extends (`->web(`) the group.
     */
    private function groupSource(string $group): string
    {
        return $this->sources->lineOf(self::BOOTSTRAP_FILE, "->group('{$group}'")
            ?? $this->sources->lineOf(self::BOOTSTRAP_FILE, "->{$group}(")
            ?? self::BOOTSTRAP_FILE.':1';
    }
}
