<?php

namespace App\Services\Parity\Inventory\Support;

use PhpParser\Node;
use PhpParser\Node\Expr\Array_;
use PhpParser\Node\Expr\ArrayDimFetch;
use PhpParser\Node\Expr\Assign;
use PhpParser\Node\Scalar\String_;
use PhpParser\NodeFinder;
use ReflectionMethod;

/**
 * Reads, without running it, the string keys a method builds an array with:
 * the rule keys of a form request's `rules()`, the fields of a resource's
 * `toArray()`. Keys of arrays nested as the value of another keyed item are
 * left out: those are options, not fields.
 */
class ArrayKeys
{
    public function __construct(private PhpFiles $files) {}

    /**
     * @return list<string>|null sorted keys, or null when the method is not found
     */
    public function of(ReflectionMethod $reflection): ?array
    {
        $method = $this->files->method((string) $reflection->getFileName(), (int) $reflection->getStartLine());

        if ($method === null) {
            return null;
        }

        $finder = new NodeFinder;
        $keys = [];

        foreach ($finder->findInstanceOf($method->stmts ?? [], Array_::class) as $array) {
            if (! $this->isNestedValue($array)) {
                $keys = [...$keys, ...$this->keysOf($array)];
            }
        }

        foreach ($finder->findInstanceOf($method->stmts ?? [], Assign::class) as $assign) {
            if ($assign->var instanceof ArrayDimFetch && $assign->var->dim instanceof String_) {
                $keys[] = $assign->var->dim->value;
            }
        }

        $keys = array_values(array_unique($keys));
        sort($keys);

        return $keys;
    }

    /**
     * The string keys of an array literal, in order.
     *
     * @return list<string>
     */
    public function keysOf(Array_ $array): array
    {
        $keys = [];

        foreach ($array->items as $item) {
            if ($item?->key instanceof String_) {
                $keys[] = $item->key->value;
            }
        }

        return $keys;
    }

    private function isNestedValue(Node $array): bool
    {
        for ($node = $array->getAttribute('parent'); $node instanceof Node; $node = $node->getAttribute('parent')) {
            if ($node instanceof Node\ArrayItem && $node->key !== null) {
                return true;
            }
        }

        return false;
    }
}
