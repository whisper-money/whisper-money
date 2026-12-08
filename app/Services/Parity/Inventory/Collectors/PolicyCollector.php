<?php

namespace App\Services\Parity\Inventory\Collectors;

use Illuminate\Support\Str;
use ReflectionClass;
use ReflectionMethod;

/**
 * Every policy under `app/Policies`, with the model it guards (by Laravel's
 * naming convention) and its abilities: the public methods it declares.
 */
class PolicyCollector extends ClassCollector
{
    private const array NOT_ABILITIES = ['before', 'after'];

    public function kind(): string
    {
        return 'policy';
    }

    protected function directory(): string
    {
        return 'Policies';
    }

    protected function signature(ReflectionClass $class): array
    {
        $model = 'App\\Models\\'.Str::beforeLast($class->getShortName(), 'Policy');

        $abilities = collect($class->getMethods(ReflectionMethod::IS_PUBLIC))
            ->filter(fn (ReflectionMethod $method): bool => $method->getDeclaringClass()->getName() === $class->getName()
                && ! $method->isStatic()
                && ! str_starts_with($method->getName(), '__')
                && ! in_array($method->getName(), self::NOT_ABILITIES, true))
            ->map(fn (ReflectionMethod $method): string => $method->getName())
            ->sort()
            ->values()
            ->all();

        return [
            'model' => class_exists($model) ? $model : null,
            'abilities' => $abilities,
        ];
    }
}
