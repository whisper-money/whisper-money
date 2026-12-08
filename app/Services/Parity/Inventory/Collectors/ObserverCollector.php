<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\ClassScanner;
use App\Services\Parity\Inventory\Support\PhpFiles;
use App\Services\Parity\Inventory\Support\SourceLocator;
use Illuminate\Database\Eloquent\Attributes\ObservedBy;
use PhpParser\Node;
use PhpParser\Node\Expr\StaticCall;
use PhpParser\Node\Identifier;
use PhpParser\Node\Name;
use PhpParser\Node\Stmt\ClassLike;
use PhpParser\Node\Stmt\ClassMethod;
use ReflectionClass;

/**
 * The model lifecycle hooks the app registers: `static::created(...)` and the
 * like inside a model's (or model trait's) `booted()` / `boot*()`, and
 * observer classes attached with `#[ObservedBy]`. Ids read
 * `observer:<Model or trait>::<event>`.
 */
class ObserverCollector implements Collector
{
    private const array EVENTS = [
        'retrieved', 'creating', 'created', 'updating', 'updated', 'saving', 'saved', 'deleting', 'deleted',
        'trashed', 'forceDeleting', 'forceDeleted', 'restoring', 'restored', 'replicating',
    ];

    public function __construct(
        private PhpFiles $files,
        private ClassScanner $classes,
        private SourceLocator $sources,
    ) {}

    public function kind(): string
    {
        return 'observer';
    }

    public function collect(): iterable
    {
        $models = $this->classes->all('Models');

        foreach ($this->files->in(['app/Models'], 'static::') as $file) {
            foreach ($this->files->find($file, StaticCall::class) as $call) {
                $owner = $this->hookOwner($call);

                if ($owner !== null) {
                    yield InventoryItem::make($this->kind(), "{$owner}::{$call->name}", $this->sources->at($file, $call->getStartLine()), [
                        'models' => $this->modelsUsing($owner, $models),
                    ]);
                }
            }
        }

        foreach ($models as $model) {
            foreach ($model->getAttributes(ObservedBy::class) as $attribute) {
                foreach ((array) ($attribute->getArguments()[0] ?? []) as $observer) {
                    yield InventoryItem::make($this->kind(), "{$model->getName()}::{$observer}", $this->sources->of($model), [
                        'models' => [$model->getName()],
                    ]);
                }
            }
        }
    }

    /**
     * The model or trait a `static::<event>()` call inside a boot method hooks, or null.
     */
    private function hookOwner(StaticCall $call): ?string
    {
        $isHook = $call->class instanceof Name && $call->class->toLowerString() === 'static'
            && $call->name instanceof Identifier && in_array($call->name->toString(), self::EVENTS, true);

        $method = $this->enclosing($call, ClassMethod::class);
        $class = $this->enclosing($call, ClassLike::class);

        if (! $isHook || $method === null || ! str_starts_with($method->name->toString(), 'boot') || $class?->namespacedName === null) {
            return null;
        }

        return $class->namespacedName->toString();
    }

    /**
     * @template T of Node
     *
     * @param  class-string<T>  $type
     * @return T|null
     */
    private function enclosing(Node $node, string $type): ?Node
    {
        for ($parent = $node->getAttribute('parent'); $parent instanceof Node; $parent = $parent->getAttribute('parent')) {
            if ($parent instanceof $type) {
                return $parent;
            }
        }

        return null;
    }

    /**
     * @param  list<ReflectionClass<object>>  $models
     * @return list<string>
     */
    private function modelsUsing(string $owner, array $models): array
    {
        return collect($models)
            ->filter(fn (ReflectionClass $model): bool => $model->isInstantiable()
                && ($model->getName() === $owner || in_array($owner, class_uses_recursive($model->getName()), true)))
            ->map(fn (ReflectionClass $model): string => $model->getName())
            ->values()
            ->all();
    }
}
