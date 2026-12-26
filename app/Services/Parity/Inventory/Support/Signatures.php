<?php

namespace App\Services\Parity\Inventory\Support;

use ReflectionClass;
use ReflectionFunctionAbstract;
use ReflectionParameter;

/**
 * Renders reflected parameters and contracts as short, stable strings.
 */
class Signatures
{
    /**
     * The constructor parameters of $class, e.g. `App\Models\User $user`.
     *
     * @param  ReflectionClass<object>  $class
     * @return list<string>
     */
    public function constructor(ReflectionClass $class): array
    {
        $constructor = $class->getConstructor();

        return $constructor === null ? [] : $this->parameters($constructor);
    }

    /**
     * @return list<string>
     */
    public function parameters(ReflectionFunctionAbstract $function): array
    {
        return array_map(
            fn (ReflectionParameter $parameter): string => trim(($parameter->getType() ?? '').' $'.$parameter->getName()),
            $function->getParameters(),
        );
    }

    /**
     * The interfaces $class implements from the given namespaces, sorted.
     *
     * @param  ReflectionClass<object>  $class
     * @param  list<string>  $namespaces
     * @return list<string>
     */
    public function contracts(ReflectionClass $class, array $namespaces): array
    {
        $contracts = array_values(array_filter(
            $class->getInterfaceNames(),
            fn (string $interface): bool => collect($namespaces)->contains(fn (string $namespace): bool => str_starts_with($interface, $namespace)),
        ));

        sort($contracts);

        return $contracts;
    }
}
