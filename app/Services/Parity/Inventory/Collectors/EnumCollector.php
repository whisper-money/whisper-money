<?php

namespace App\Services\Parity\Inventory\Collectors;

use ReflectionClass;
use ReflectionEnum;
use ReflectionEnumBackedCase;
use ReflectionEnumUnitCase;

/**
 * Every enum under `app/Enums`, with its cases and their backing values.
 */
class EnumCollector extends ClassCollector
{
    public function kind(): string
    {
        return 'enum';
    }

    protected function directory(): string
    {
        return 'Enums';
    }

    protected function accepts(ReflectionClass $class): bool
    {
        return $class->isEnum();
    }

    protected function signature(ReflectionClass $class): array
    {
        $enum = new ReflectionEnum($class->getName());

        return [
            'backing' => $enum->isBacked() ? (string) $enum->getBackingType() : null,
            'cases' => collect($enum->getCases())
                ->mapWithKeys(fn (ReflectionEnumUnitCase $case): array => [
                    $case->getName() => $case instanceof ReflectionEnumBackedCase ? $case->getBackingValue() : null,
                ])
                ->all(),
        ];
    }
}
