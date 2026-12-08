<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\ClassScanner;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Support\Arr;
use Laravel\Mcp\Server\Primitive;
use Laravel\Mcp\Server\Prompt;
use Laravel\Mcp\Server\Resource;
use Laravel\Mcp\Server\Tool;

/**
 * Every MCP tool, resource and prompt under `app/Mcp`, described the way the
 * server lists them to clients (minus the prose description). Ids read
 * `mcp:tool:<name>`, `mcp:resource:<uri>` and `mcp:prompt:<name>`.
 */
class McpCollector implements Collector
{
    /** @var array<string, class-string<Primitive>> */
    private const array PRIMITIVES = [
        'tool' => Tool::class,
        'resource' => Resource::class,
        'prompt' => Prompt::class,
    ];

    public function __construct(
        private ClassScanner $classes,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'mcp';
    }

    public function collect(): iterable
    {
        foreach ($this->classes->all('Mcp') as $class) {
            $type = collect(self::PRIMITIVES)->search(fn (string $parent): bool => $class->isSubclassOf($parent));

            if ($type === false || ! $class->isInstantiable()) {
                continue;
            }

            /** @var Primitive $primitive */
            $primitive = app($class->getName());
            $listing = Arr::except($primitive->toArray(), ['description', 'title', 'icons', '_meta']);
            $key = $type === 'resource' ? $listing['uri'] : $listing['name'];

            yield InventoryItem::make($this->kind(), "{$type}:{$key}", $this->sources->of($class), [
                'class' => $class->getName(),
                ...$listing,
            ]);
        }
    }
}
