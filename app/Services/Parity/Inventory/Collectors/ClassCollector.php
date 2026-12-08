<?php

namespace App\Services\Parity\Inventory\Collectors;

use App\Services\Parity\Inventory\InventoryItem;
use App\Services\Parity\Inventory\Support\ClassScanner;
use App\Services\Parity\Inventory\Support\Signatures;
use App\Services\Parity\Inventory\Support\SourceLocator;
use ReflectionClass;

/**
 * Base for the kinds that are one class each under a directory of `app/`:
 * the id is the class name, the source its declaration.
 */
abstract class ClassCollector implements Collector
{
    public function __construct(
        protected ClassScanner $classes,
        protected SourceLocator $sources,
        protected Signatures $signatures,
    ) {}

    /**
     * The directory to scan, relative to `app/`.
     */
    abstract protected function directory(): string;

    /**
     * @param  ReflectionClass<object>  $class
     * @return array<string, mixed>
     */
    abstract protected function signature(ReflectionClass $class): array;

    /**
     * @param  ReflectionClass<object>  $class
     */
    protected function accepts(ReflectionClass $class): bool
    {
        return $class->isInstantiable();
    }

    public function collect(): iterable
    {
        foreach ($this->classes->all($this->directory()) as $class) {
            if ($this->accepts($class)) {
                yield InventoryItem::make($this->kind(), $class->getName(), $this->sources->of($class), $this->signature($class));
            }
        }
    }
}
