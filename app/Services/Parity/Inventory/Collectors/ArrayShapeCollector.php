<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\Support\ArrayKeys;
use App\Services\Parity\Inventory\Support\ClassScanner;
use App\Services\Parity\Inventory\Support\Signatures;
use App\Services\Parity\Inventory\Support\SourceLocator;
use ReflectionClass;

/**
 * Base for classes whose contract is the keys of the array one method
 * returns: form requests (`rules()`) and API resources (`toArray()`).
 */
abstract class ArrayShapeCollector extends ClassCollector
{
    public function __construct(
        ClassScanner $classes,
        SourceLocator $sources,
        Signatures $signatures,
        private ArrayKeys $keys,
    ) {
        parent::__construct($classes, $sources, $signatures);
    }

    /**
     * @return class-string
     */
    abstract protected function parent(): string;

    /**
     * The method whose array is the contract.
     */
    abstract protected function method(): string;

    /**
     * The signature key the array's keys are listed under.
     */
    abstract protected function label(): string;

    protected function accepts(ReflectionClass $class): bool
    {
        return parent::accepts($class) && $class->isSubclassOf($this->parent());
    }

    protected function signature(ReflectionClass $class): array
    {
        $method = $class->hasMethod($this->method()) ? $class->getMethod($this->method()) : null;
        $declaredByApp = $method !== null && $this->sources->package((string) $method->getFileName()) === null;

        return [$this->label() => $declaredByApp ? $this->keys->of($method) : null];
    }
}
