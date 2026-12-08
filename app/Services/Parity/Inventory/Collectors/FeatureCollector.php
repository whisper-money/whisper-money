<?php

namespace App\Services\Parity\Inventory\Collectors;

use ReflectionClass;

/**
 * Every Pennant feature class under `app/Features`, with the scope its
 * `resolve()` takes and what it resolves to.
 */
class FeatureCollector extends ClassCollector
{
    public function kind(): string
    {
        return 'feature';
    }

    protected function directory(): string
    {
        return 'Features';
    }

    protected function signature(ReflectionClass $class): array
    {
        if (! $class->hasMethod('resolve')) {
            return ['resolve' => null];
        }

        $resolve = $class->getMethod('resolve');

        return [
            'resolve' => $this->signatures->parameters($resolve),
            'returns' => (string) $resolve->getReturnType(),
        ];
    }
}
