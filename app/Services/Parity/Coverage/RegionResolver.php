<?php

namespace App\Services\Parity\Coverage;

use App\Services\Parity\Inventory\Collectors\InertiaPageCollector;
use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\PhpFiles;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Closure;
use Illuminate\Contracts\Console\Kernel;
use Illuminate\Routing\RedirectController;
use Illuminate\Routing\ViewController;
use Illuminate\Support\Str;
use PhpParser\Node\Expr\ArrowFunction;
use PhpParser\Node\Expr\Closure as ClosureNode;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\Node\FunctionLike;
use ReflectionClass;
use ReflectionMethod;

/**
 * The code whose execution means an inventory item ran, so that a test that
 * executes any of its lines covers the item:
 *
 * - route: its controller method or closure body;
 * - job, command, mcp, middleware alias, schedule: `handle()` (else `__invoke()`, else every method)
 *   written in the class, or in the command or job a schedule entry runs; for an MCP tool, resource
 *   or prompt, not the metadata methods listing them runs;
 * - listener: its method, or the closure body; observer: the hook closure body, or the observer's methods;
 * - notification, mailable, policy: every method but the constructor; event: every method;
 * - form-request: `rules()` (every method when it has none); api-resource: `toArray()`; feature: `resolve()`;
 * - inertia: every `Inertia::render` call of the page.
 *
 * Lines that also run when a closure is defined are left out (its first and
 * last, and every line of an arrow function, whose body pcov counts as run when
 * it is defined): route files load and providers boot in every test, so they
 * would credit any test with the item.
 *
 * Null means coverage can't tell for that item: enums and middleware groups are
 * declarations with no code of their own, config keys are mostly read at boot,
 * redirect/view routes run only framework code, and an arrow function or a
 * closure that fits on its definition lines has no line of its own.
 * An item whose class, method or closure is not in the code any more throws:
 * the inventory is stale.
 */
final class RegionResolver
{
    private const array ENTRY_METHODS = ['handle', '__invoke'];

    /** What an MCP server reads off every tool, resource and prompt to list them. */
    private const array MCP_METADATA_METHODS = ['__construct', 'name', 'title', 'description', 'schema', 'outputSchema', 'annotations', 'meta', 'uri', 'mimeType', 'arguments', 'shouldRegister'];

    /** @var array<string, Closure(InventoryItem): (list<CodeRegion>|null)> kind → how to resolve its items */
    private array $strategies;

    /** @var array<string, list<string>>|null page → render sources */
    private ?array $renders = null;

    public function __construct(
        private PhpFiles $files,
        private SourceLocator $sources,
        private InertiaPageCollector $pages,
        private Kernel $artisan,
    ) {
        $entryOfSignatureClass = fn (InventoryItem $item): array => $this->entry(Str::before((string) ($item->signature['class'] ?? ''), ':'));
        $methodsButConstructor = fn (InventoryItem $item): array => $this->allMethods($this->key($item), except: ['__construct']);

        $this->strategies = [
            'api-resource' => fn (InventoryItem $item): array => $this->methods($this->key($item), ['toArray']),
            'command' => $entryOfSignatureClass,
            'event' => fn (InventoryItem $item): array => $this->allMethods($this->key($item)),
            'feature' => fn (InventoryItem $item): array => $this->methods($this->key($item), ['resolve', '__invoke']),
            'form-request' => fn (InventoryItem $item): array => $this->entry($this->key($item), ['rules']),
            'inertia' => $this->inertia(...),
            'job' => fn (InventoryItem $item): array => $this->entry($this->key($item)),
            'listener' => $this->listener(...),
            'mailable' => $methodsButConstructor,
            // A tool's schema and description run on every `tools/list`, not when it is called.
            'mcp' => fn (InventoryItem $item): array => $this->entry((string) ($item->signature['class'] ?? ''), except: self::MCP_METADATA_METHODS),
            'middleware' => fn (InventoryItem $item): ?array => str_starts_with($this->key($item), 'group:') ? null : $entryOfSignatureClass($item),
            'notification' => $methodsButConstructor,
            'observer' => $this->observer(...),
            'policy' => $methodsButConstructor,
            'route' => $this->route(...),
            'schedule' => $this->schedule(...),
        ];
    }

    /**
     * @return list<CodeRegion>|null null when coverage can't tell whether $item ran
     *
     * @throws UnresolvableItem when the code $item points to is gone
     */
    public function resolve(InventoryItem $item): ?array
    {
        $strategy = $this->strategies[$item->kind] ?? null;

        return $strategy === null ? null : $strategy($item);
    }

    /**
     * @return list<CodeRegion>|null
     */
    private function route(InventoryItem $item): ?array
    {
        $action = (string) ($item->signature['action'] ?? '');

        if ($action === 'Closure') {
            return $this->closureAt($item->source);
        }

        [$class, $method] = $this->classAndMethod($action, '__invoke');

        if (in_array($class, [RedirectController::class, ViewController::class], true)) {
            return null;
        }

        return $this->methods($class, [$method]);
    }

    /**
     * A schedule entry runs an Artisan command (its first word) or, for a job, the job class.
     *
     * @return list<CodeRegion>
     */
    private function schedule(InventoryItem $item): array
    {
        $task = (string) ($item->signature['task'] ?? '');
        $command = $this->artisan->all()[Str::before($task, ' ')] ?? null;

        return $this->entry($command === null ? $task : $command::class);
    }

    /**
     * @return list<CodeRegion>
     */
    private function listener(InventoryItem $item): array
    {
        $key = $this->key($item);

        if (str_starts_with($key, 'closure:')) {
            return $this->closureAt($item->source);
        }

        [$class, $method] = $this->classAndMethod($key, 'handle');

        return $this->methods($class, [$method]);
    }

    /**
     * @return list<CodeRegion>
     */
    private function observer(InventoryItem $item): array
    {
        $observer = Str::afterLast($this->key($item), '::');

        return class_exists($observer) ? $this->allMethods($observer, except: ['__construct']) : $this->closureAt($item->source);
    }

    /**
     * @return list<CodeRegion>
     */
    private function inertia(InventoryItem $item): array
    {
        if ($this->renders === null) {
            $this->renders = [];

            foreach ($this->pages->renders() as [$page, $source]) {
                $this->renders[$page][] = $source;
            }
        }

        return array_map(function (string $source): CodeRegion {
            [$file, $line] = $this->location($source);

            $call = collect($this->files->find(base_path($file), StaticCall::class))
                ->first(fn (StaticCall $call): bool => $call->getStartLine() === $line)
                ?? throw new UnresolvableItem("No Inertia::render call starts at {$source}.");

            return CodeRegion::span($file, $line, $call->getEndLine())->without($this->linesRunOnDefinition($file));
        }, $this->renders[$this->key($item)] ?? throw new UnresolvableItem("No Inertia::render call renders {$this->key($item)}."));
    }

    /**
     * The entry point of a class: the first of $names written in it (`handle()`,
     * else `__invoke()` for a class run as a unit of work), else every method
     * written in it but $except. One inherited from a base class doesn't count:
     * every subclass runs it.
     *
     * @param  list<string>  $names
     * @param  list<string>  $except
     * @return list<CodeRegion>
     */
    private function entry(string $class, array $names = self::ENTRY_METHODS, array $except = ['__construct']): array
    {
        $own = $this->ownMethods($class);

        foreach ($names as $name) {
            if (isset($own[$name])) {
                return [$this->body($own[$name])];
            }
        }

        return $this->allMethods($class, $except);
    }

    /**
     * The bodies of the methods $names of $class.
     *
     * @param  list<string>  $names
     * @return list<CodeRegion>
     */
    private function methods(string $class, array $names): array
    {
        $existing = array_values(array_filter($names, fn (string $name): bool => method_exists($this->existing($class), $name)));

        if ($existing === []) {
            throw new UnresolvableItem("{$class} has no ".implode(' or ', $names).' method.');
        }

        return array_map(fn (string $name): CodeRegion => $this->body(new ReflectionMethod($class, $name)), $existing);
    }

    /**
     * The bodies of the methods written in $class itself.
     *
     * @param  list<string>  $except
     * @return list<CodeRegion>
     */
    private function allMethods(string $class, array $except = []): array
    {
        return array_values(array_map($this->body(...), array_diff_key($this->ownMethods($class), array_flip($except))));
    }

    /**
     * The methods with a body written in $class's own file: not inherited ones,
     * nor a trait's, which other classes run too.
     *
     * @return array<string, ReflectionMethod>
     */
    private function ownMethods(string $class): array
    {
        $reflection = new ReflectionClass($this->existing($class));
        $own = [];

        foreach ($reflection->getMethods() as $method) {
            if ($method->getFileName() === $reflection->getFileName() && ! $method->isAbstract()) {
                $own[$method->getName()] = $method;
            }
        }

        return $own;
    }

    /**
     * @return class-string
     */
    private function existing(string $class): string
    {
        if (! class_exists($class)) {
            throw new UnresolvableItem("Class {$class} does not exist.");
        }

        return $class;
    }

    private function body(ReflectionMethod $method): CodeRegion
    {
        return CodeRegion::span($this->sources->relative((string) $method->getFileName()), (int) $method->getStartLine(), (int) $method->getEndLine());
    }

    /**
     * The body of the closure that starts at $source, without its first and last
     * lines, which also run when the closure is defined. An arrow function has no
     * line of its own: pcov counts its body as run when it is defined.
     *
     * @return list<CodeRegion>
     */
    private function closureAt(string $source): array
    {
        [$file, $line] = $this->location($source);

        $closure = collect($this->closures($file))->first(fn (FunctionLike $closure): bool => $closure->getStartLine() === $line)
            ?? throw new UnresolvableItem("No closure starts at {$source}.");

        return [CodeRegion::span($file, $line + 1, $closure->getEndLine() - 1)->without($this->linesRunOnDefinition($file))];
    }

    /**
     * The lines of $file that run when a closure is defined, called or not: the
     * first and last line of a closure, every line of an arrow function.
     *
     * @return list<int>
     */
    private function linesRunOnDefinition(string $file): array
    {
        return collect($this->closures($file))
            ->flatMap(fn (FunctionLike $closure): array => $closure instanceof ArrowFunction
                ? range($closure->getStartLine(), $closure->getEndLine())
                : [$closure->getStartLine(), $closure->getEndLine()])
            ->unique()
            ->values()
            ->all();
    }

    /**
     * @return list<ClosureNode|ArrowFunction>
     */
    private function closures(string $file): array
    {
        return [
            ...$this->files->find(base_path($file), ClosureNode::class),
            ...$this->files->find(base_path($file), ArrowFunction::class),
        ];
    }

    /**
     * `Class@method`, with $default when there is no method.
     *
     * @return array{string, string}
     */
    private function classAndMethod(string $action, string $default): array
    {
        return explode('@', $action, 2) + [1 => $default];
    }

    /**
     * What follows `<kind>:` in the item's id: a class name for most kinds.
     */
    private function key(InventoryItem $item): string
    {
        return Str::after($item->id, "{$item->kind}:");
    }

    /**
     * @return array{string, int}
     */
    private function location(string $source): array
    {
        return [Str::beforeLast($source, ':'), (int) Str::afterLast($source, ':')];
    }
}
